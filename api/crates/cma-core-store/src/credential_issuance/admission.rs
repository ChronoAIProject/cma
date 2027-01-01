//! Record the request of one credential before it is sent, and its result after it was accepted.
//!
//! Each transaction also writes the Sandbox of the operation that admits the issuance, so an
//! operation that lost its Sandbox writes neither.

use std::future::Future;

use cma_kit_mongo::{retry::transient_retry_delay, transactions::is_transient};
use cma_operation_runner::fenced_timeout::OperationContext;
use cma_sandbox_domain::{
    lease::MajorOpKind,
    outbox_debt::{DispatchReservation, GuardRef, PreparedMintIdentity},
    OpExecPhase,
};
use layer2_core::{
    sandbox::{store::SandboxStoreError, Sandbox},
    DerivedOpKey, SandboxId, SubjectId,
};
use mongodb::{
    bson::{doc, serialize_to_document, Document},
    error::Error,
    Client, ClientSession, Collection,
};
use serde::Serialize;

use super::{
    admission_rules::{
        credential_accepted, issuance_admitted, issuance_next, issuance_written,
        mint_dispatch_admission, mint_guard_request, never_issued, operation_issues, parent_staged,
        recorded_mint_state, reserve_step, AcceptedCredential, IssuanceEnd, IssuanceNext,
        IssuingOperation, MintDispatch, MintDispatchAdmission, MintGuardRequest, PreviousIssuance,
        RequestedIssuance, ReserveStep, Staged,
    },
    record::{corrupt, decode, document, unavailable, validate, IssuanceWriteError},
    CredentialCustodyError, CredentialIssuance, IssuanceIdentity, IssuanceState,
};
use crate::{
    agent_commands::records::integer,
    guarded::{transition_with_fence_where, GuardedWriteError, TransitionOutcome},
    outbox_debt_storage::WriterError,
    retained_provider_readback::{
        revive_readback::executing_before_deadline, ReviveCredentialRenewal,
    },
    sandbox_storage::retirement_receipt::TRANSACTION_ATTEMPTS,
    sandbox_transactions::{
        phase_write::{abort_attempt, observe_commit, TransactionMeasurement},
        phase_write_rules::{phase_outcome, PhaseResult},
        takeover_guards::{create_guard, settled_revive_mint, MintIntent},
        ApplyError,
    },
    transaction_terminal::publication::{commit_transaction, start_transaction},
    work_schema::{numbered_phase::operation_phase_filter, writer_floor::retain_rows},
};

/// A guard that is already reserved or that another operation took refuses the request.
#[doc(hidden)]
// formal: core — Preserve the writer outcome and return the checked dispatch admission, carrying the same MongoDB error or the original store error text. | credential_issuance::admission_rules::mint_dispatch_admission
pub fn dispatch_reserved(
    answer: Result<DispatchReservation, WriterError>,
) -> Result<bool, IssuanceWriteError> {
    let outcome = match answer {
        Ok(DispatchReservation::Reserved) => MintDispatch::Reserved,
        Ok(DispatchReservation::Existing) => MintDispatch::Existing,
        Err(WriterError::StaleFence) => MintDispatch::StaleFence,
        Err(WriterError::Superseded) => MintDispatch::Superseded,
        Err(WriterError::Mongo(error)) => MintDispatch::Driver(error),
        Err(
            error @ (WriterError::Invalid(_)
            | WriterError::Missing
            | WriterError::DuplicateConflict),
        ) => MintDispatch::Unavailable(error),
    };
    match mint_dispatch_admission(outcome) {
        MintDispatchAdmission::Admitted => Ok(true),
        MintDispatchAdmission::Refused => Ok(false),
        MintDispatchAdmission::Driver(error) => Err(IssuanceWriteError::Driver(error)),
        MintDispatchAdmission::Unavailable(error) => Err(unavailable(error).into()),
    }
}

/// Counts the writes of admitted issuances on the row of their Sandbox.
pub const ISSUANCE_COUNTER: &str = "credential_issuance_fence";

/// The operation that admits one issuance, with `G` as the claim of the credential maintenance on
/// a running Sandbox.
#[derive(Debug)]
pub enum IssuanceAuthority<'a, G> {
    Create(&'a OperationContext),
    Revive(&'a OperationContext),
    Active(&'a G),
}

impl<G> Clone for IssuanceAuthority<'_, G> {
    // formal: no decision — Copy the borrowed operation.
    fn clone(&self) -> Self {
        *self
    }
}

impl<G> Copy for IssuanceAuthority<'_, G> {}

/// The identity of the only issuance that an operation admits for one generation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdmittedIssuance<'a> {
    pub key: DerivedOpKey,
    pub fence: u64,
    pub member: &'a str,
}

/// The records of other owners that an admitted issuance reads and writes.
pub trait IssuanceOwners: Sync {
    /// A claim of the credential maintenance on a running Sandbox.
    type Grant: Sync;
    type Measurement: TransactionMeasurement;

    /// Start to measure one transaction of a Create or a Revive.
    fn measure(&self, operation: MajorOpKind) -> Self::Measurement;

    /// Name the issuance that a claim of the maintenance admits.
    fn admitted<'g>(
        &self,
        grant: &'g Self::Grant,
        sandbox: &Sandbox,
        generation: u64,
    ) -> Result<AdmittedIssuance<'g>, CredentialCustodyError>;

    /// Write the running Sandbox only while it still has this claim.
    fn write_active(
        &self,
        grant: &Self::Grant,
        sandbox: &Sandbox,
        mutation: Document,
        session: &mut ClientSession,
    ) -> impl Future<Output = Result<TransitionOutcome, IssuanceWriteError>> + Send;

    /// Reserve the guard of a mint for one request. A guard that is already reserved refuses it.
    fn reserve_guard(
        &self,
        guard: &GuardRef,
        prepared: &PreparedMintIdentity,
        session: &mut ClientSession,
    ) -> impl Future<Output = Result<bool, IssuanceWriteError>> + Send;
}

/// What the provider issued for a recorded request.
#[derive(Debug, Clone, Copy)]
pub struct IssuedCredential<'a> {
    pub sandbox: &'a SandboxId,
    pub owner: &'a SubjectId,
    pub generation: u64,
    /// Whether the platform issued the credential itself.
    pub managed: bool,
    /// Whether its route is the one of the connection that the Sandbox selected.
    pub fits_connection: bool,
}

/// The rows of admitted issuances, with `C` as the sealed credential.
pub struct AdmittedIssuances<'a, C: Send + Sync, O> {
    pub client: &'a Client,
    pub sandboxes: &'a Collection<Document>,
    pub intents: &'a Collection<Document>,
    pub credentials: &'a Collection<C>,
    pub owners: O,
}

struct Admission<'a, G> {
    sandbox: &'a Sandbox,
    authority: IssuanceAuthority<'a, G>,
    intent: &'a CredentialIssuance,
}

/// What one transaction writes beside the Sandbox.
enum Staging<C> {
    /// The request before it is sent.
    Reserve { row: Document },
    /// The sealed result of exactly this request.
    Accept {
        request: Document,
        row: Document,
        credential: C,
    },
}

type WriteEnd = IssuanceEnd<CredentialCustodyError, Error>;

impl<C: Serialize + Send + Sync, O: IssuanceOwners> AdmittedIssuances<'_, C, O> {
    /// Record a request before it is sent. False means that another issuance keeps its place.
    // formal: core — Check the issuance against its operation before the first transaction. | MongoDB driver | Return the encoder error of the record unchanged. | credential_issuance::admission_rules::issuance_admitted
    pub async fn reserve(
        &self,
        sandbox: &Sandbox,
        authority: IssuanceAuthority<'_, O::Grant>,
        intent: &CredentialIssuance,
    ) -> Result<bool, CredentialCustodyError> {
        self.check(sandbox, authority, intent)?;
        let admission = Admission {
            sandbox,
            authority,
            intent,
        };
        let staging = Staging::Reserve {
            row: document(intent)?,
        };
        self.write(&admission, &staging).await
    }

    /// Accept the result of a recorded request. False means that the operation or the request no
    /// longer stands, so the caller keeps the key of the credential.
    // formal: core — Check the request and its result before the credential is sealed. | MongoDB driver and BSON | The seal returns its own error. Every try writes the same sealed credential. | credential_issuance::admission_rules::credential_accepted
    pub async fn accept(
        &self,
        sandbox: &Sandbox,
        authority: IssuanceAuthority<'_, O::Grant>,
        intent: &CredentialIssuance,
        issued: IssuedCredential<'_>,
        seal: impl FnOnce() -> Result<C, CredentialCustodyError>,
    ) -> Result<bool, CredentialCustodyError> {
        self.check(sandbox, authority, intent)?;
        if !credential_accepted(AcceptedCredential {
            sandboxes: (intent.sandbox_id.as_str(), issued.sandbox.as_str()),
            owners: (intent.owner.as_str(), issued.owner.as_str()),
            generations: (intent.generation, issued.generation),
            managed: issued.managed,
            fits_connection: issued.fits_connection,
        }) {
            return Err(corrupt());
        }
        let record = serialize_to_document(intent).map_err(unavailable)?;
        let request = doc! {
            "_id": sandbox.id.as_str(),
            "$expr": { "$eq": ["$record", { "$literal": record }] },
        };
        let mut accepted = intent.clone();
        accepted.state = IssuanceState::Accepted;
        let admission = Admission {
            sandbox,
            authority,
            intent,
        };
        let staging = Staging::Accept {
            request,
            row: document(&accepted)?,
            credential: seal()?,
        };
        self.write(&admission, &staging).await
    }

    /// Require the one issuance that this operation admits for the next credential.
    // formal: core — Check the record, then the operation, then the identity that it admits. | Key library | The claim of the maintenance names its own identity or returns its own error. | credential_issuance::admission_rules::operation_issues
    fn check(
        &self,
        sandbox: &Sandbox,
        authority: IssuanceAuthority<'_, O::Grant>,
        intent: &CredentialIssuance,
    ) -> Result<(), CredentialCustodyError> {
        validate(intent)?;
        if !operation_issues(issuing_operation(sandbox, authority), intent.generation) {
            return Err(corrupt());
        }
        let admitted = match authority {
            IssuanceAuthority::Create(ctx) | IssuanceAuthority::Revive(ctx) => AdmittedIssuance {
                key: ctx.keys().credential_issuance_key(),
                fence: ctx.lease.originating_fence(),
                member: &ctx.lease.owner_member,
            },
            IssuanceAuthority::Active(grant) => {
                self.owners.admitted(grant, sandbox, intent.generation)?
            }
        };
        if !request_admitted(sandbox, intent, &admitted) {
            return Err(corrupt());
        }
        Ok(())
    }

    /// Write one issuance in a bounded number of transactions.
    // formal: core — Repeat only a try that wrote nothing and return every other end. | MongoDB driver and Tokio | The counter rule of the Kit spaces the tries. | credential_issuance::admission_rules::issuance_next
    async fn write(
        &self,
        admission: &Admission<'_, O::Grant>,
        staging: &Staging<C>,
    ) -> Result<bool, CredentialCustodyError> {
        let mut tried = 0;
        loop {
            match issuance_next(self.attempt(admission, staging).await) {
                IssuanceNext::Answer(written) => return Ok(written),
                IssuanceNext::Refuse(error) => return Err(error),
                IssuanceNext::Unavailable(error) => return Err(unavailable(error)),
                IssuanceNext::Again(error) => {
                    tried += 1;
                    if tried == TRANSACTION_ATTEMPTS {
                        return Err(unavailable(error));
                    }
                    tokio::time::sleep(transient_retry_delay(tried)).await;
                }
            }
        }
    }

    /// Run one transaction, measure it and name its end.
    // formal: blocked — Open a transaction, stage its rows and send one commit or one abort. | Awaited MongoDB driver | admission_rules::issuance_next decides what follows each end, and sandbox_transactions::phase_write_rules::phase_outcome what is measured. | issuance_admission::bounded_retry_exhaustion_returns_unavailable
    async fn attempt(&self, admission: &Admission<'_, O::Grant>, staging: &Staging<C>) -> WriteEnd {
        let measurement = match (staging, admission.authority) {
            (
                Staging::Reserve { .. },
                IssuanceAuthority::Create(ctx) | IssuanceAuthority::Revive(ctx),
            ) => Some(self.owners.measure(ctx.lease.op_kind)),
            _ => None,
        };
        let mut session = match self.open().await {
            Ok(session) => session,
            Err(error) => {
                let transient = is_transient(&error);
                finish(measurement, PhaseResult::StartFailed { transient });
                return IssuanceEnd::Driver { transient, error };
            }
        };
        let (result, mut end) = match self.stage(admission, staging, &mut session).await {
            Ok(Staged::Written) => {
                let committed = commit_transaction(&mut session).await;
                finish(measurement, observe_commit(&committed));
                return IssuanceEnd::Sent(committed);
            }
            Ok(Staged::Refused) => (
                PhaseResult::Refused,
                IssuanceEnd::Refused { unaborted: None },
            ),
            Ok(Staged::AuthorityLost) => (PhaseResult::Refused, IssuanceEnd::Custody(corrupt())),
            Err(error) => failed_write(error),
        };
        let aborted = abort_attempt(&mut session, measurement, phase_outcome(result)).await;
        if let IssuanceEnd::Refused { unaborted } = &mut end {
            *unaborted = aborted.err();
        }
        end
    }

    // formal: no decision — Open a session and its transaction.
    async fn open(&self) -> Result<ClientSession, Error> {
        let mut session = self.client.start_session().await?;
        start_transaction(&mut session).await?;
        Ok(session)
    }

    /// Stage the rows of one transaction with the row of the Sandbox.
    // formal: core — Write the Sandbox in both transactions and name what its loss means. | MongoDB driver | A request goes first, so that its reads cannot hold back the heartbeat of the Sandbox. A result goes last. A refused row ends the transaction at once. | credential_issuance::admission_rules::parent_staged
    async fn stage(
        &self,
        admission: &Admission<'_, O::Grant>,
        staging: &Staging<C>,
        session: &mut ClientSession,
    ) -> Result<Staged, IssuanceWriteError> {
        match staging {
            Staging::Reserve { row } => {
                if !self.stage_request(admission, row, session).await? {
                    return Ok(Staged::Refused);
                }
                let parent = self.write_parent(admission, session).await?;
                Ok(parent_staged(true, parent))
            }
            Staging::Accept {
                request,
                row,
                credential,
            } => {
                let parent = self.write_parent(admission, session).await?;
                let staged = parent_staged(false, parent);
                if staged != Staged::Written {
                    return Ok(staged);
                }
                self.stage_result(request, row, credential, session).await
            }
        }
    }

    /// Put the request in the place of the previous issuance, or where none ever was.
    // formal: core — Read the place of the request, write one row and reserve the guard of a Create. | MongoDB driver | The filter repeats the previous operation, so a changed row refuses the write. | credential_issuance::admission_rules::issuance_written
    async fn stage_request(
        &self,
        admission: &Admission<'_, O::Grant>,
        row: &Document,
        session: &mut ClientSession,
    ) -> Result<bool, IssuanceWriteError> {
        let id = admission.sandbox.id.as_str();
        let stored = self
            .intents
            .find_one(doc! { "_id": id })
            .session(&mut *session)
            .await?;
        let place = match stored {
            Some(stored) => {
                let previous = decode(stored)?;
                if !self.replaceable(admission, &previous, session).await? {
                    return Ok(false);
                }
                doc! { "_id": id, "record.operation_id": previous.operation_id }
            }
            None => {
                let sandbox = self
                    .sandboxes
                    .find_one(doc! { "_id": id })
                    .projection(doc! { ISSUANCE_COUNTER: 1 })
                    .session(&mut *session)
                    .await?
                    .ok_or_else(corrupt)?;
                if !has_never_issued(&sandbox) {
                    return Err(corrupt().into());
                }
                doc! { "_id": id, "record": { "$exists": false } }
            }
        };
        let credentials = self.credentials.clone_with_type::<Document>();
        retain_rows(&credentials, session).await?;
        let written = self
            .intents
            .replace_one(place, row.clone())
            .upsert(true)
            .session(&mut *session)
            .await?;
        if !issuance_written(written.matched_count, written.upserted_id.is_some()) {
            return Ok(false);
        }
        self.stage_guard(admission, session).await
    }

    /// Whether the previous issuance gives its place to this one.
    // formal: core — Read the settlement of an unanswered issuance only if its place may become free. | MongoDB driver | Compare the owner and the operation as library values. | credential_issuance::admission_rules::reserve_step
    async fn replaceable(
        &self,
        admission: &Admission<'_, O::Grant>,
        previous: &CredentialIssuance,
        session: &mut ClientSession,
    ) -> Result<bool, IssuanceWriteError> {
        let Admission {
            sandbox, intent, ..
        } = admission;
        let mut observed = PreviousIssuance {
            same_owner: previous.owner == sandbox.owner,
            same_operation: previous.operation_id == intent.operation_id,
            generation: previous.generation,
            state: previous.state,
            settled: None,
        };
        let current = sandbox.credential.key_generation;
        let mut step = reserve_step(observed, current, intent.generation);
        if step == ReserveStep::ReadSettlement {
            let database = self.client.database(&self.sandboxes.namespace().db);
            let settled = settled_revive_mint(&database, session, &mint_intent(previous))
                .await
                .map_err(settlement_error)?;
            observed.settled = Some(settled);
            step = reserve_step(observed, current, intent.generation);
        }
        Ok(step == ReserveStep::Replace)
    }

    /// Reserve the revocation guard of a Create for its recorded request.
    // formal: core — Pass the recorded request of a Create to the guard of its operation. | MongoDB driver | The debt owner answers whether the guard was free. | credential_issuance::admission_rules::mint_guard_request
    async fn stage_guard(
        &self,
        admission: &Admission<'_, O::Grant>,
        session: &mut ClientSession,
    ) -> Result<bool, IssuanceWriteError> {
        let create = match admission.authority {
            IssuanceAuthority::Create(ctx) => Some(ctx),
            IssuanceAuthority::Revive(_) | IssuanceAuthority::Active(_) => None,
        };
        match (
            mint_guard_request(create.is_some(), &admission.intent.identity),
            create,
        ) {
            (
                MintGuardRequest::Reserve {
                    provider_identity,
                    request_digest,
                },
                Some(ctx),
            ) => {
                let guard = create_guard(&ctx.lease, admission.sandbox);
                let prepared = PreparedMintIdentity {
                    provider_identity: provider_identity.clone(),
                    request_digest: request_digest.clone(),
                };
                self.owners.reserve_guard(&guard, &prepared, session).await
            }
            (MintGuardRequest::NotNeeded, _) => Ok(true),
            (MintGuardRequest::Unrecorded | MintGuardRequest::Reserve { .. }, _) => {
                Err(corrupt().into())
            }
        }
    }

    /// Put the accepted result in the place of exactly its request and keep the sealed credential.
    // formal: core — Write the result on one row and insert its credential in the same transaction. | MongoDB driver | The filter repeats the whole request. | credential_issuance::admission_rules::issuance_written
    async fn stage_result(
        &self,
        request: &Document,
        row: &Document,
        credential: &C,
        session: &mut ClientSession,
    ) -> Result<Staged, IssuanceWriteError> {
        let written = self
            .intents
            .replace_one(request.clone(), row.clone())
            .session(&mut *session)
            .await?;
        if !issuance_written(written.matched_count, false) {
            return Ok(Staged::Refused);
        }
        self.credentials
            .insert_one(credential)
            .session(session)
            .await?;
        Ok(Staged::Written)
    }

    /// Count the issuance on the Sandbox only while its operation still holds it.
    // formal: blocked — Write the Sandbox under the status, the fence and the whole condition of its operation. | Awaited MongoDB driver | The guarded write names its outcome, and admission_rules::parent_staged what a lost Sandbox means. The test reads the sent filters. | issuance_admission::each_operation_writes_only_the_sandbox_that_it_holds
    async fn write_parent(
        &self,
        admission: &Admission<'_, O::Grant>,
        session: &mut ClientSession,
    ) -> Result<TransitionOutcome, IssuanceWriteError> {
        let Admission {
            sandbox,
            authority,
            intent,
        } = admission;
        let mutation = doc! { "$inc": { ISSUANCE_COUNTER: 1_i64 } };
        let (ctx, status, condition) = match *authority {
            IssuanceAuthority::Create(ctx) => {
                (ctx, "provisioning", create_condition(sandbox, ctx)?)
            }
            IssuanceAuthority::Revive(ctx) => (
                ctx,
                "reviving",
                revive_condition(sandbox, ctx, intent.generation)?,
            ),
            IssuanceAuthority::Active(grant) => {
                return self
                    .owners
                    .write_active(grant, sandbox, mutation, session)
                    .await;
            }
        };
        transition_with_fence_where(
            self.sandboxes,
            session,
            sandbox.id.as_str(),
            ctx.lease.op_fence,
            status,
            condition,
            mutation,
        )
        .await
        .map_err(guarded_write)
    }
}

// formal: blocked — Finish the measurement of a transaction that has one. | Caller's recorder | sandbox_transactions::phase_write_rules::phase_outcome decides the measured outcome. | issuance_admission::retries_write_conflict_on_start_apply_and_commit_retry
fn finish<M: TransactionMeasurement>(measurement: Option<M>, result: PhaseResult) {
    if let Some(measurement) = measurement {
        measurement.finish(phase_outcome(result));
    }
}

/// Name a failure of the staged rows for the recorder and for the next step.
// formal: blocked — Keep the refusal and ask the Kit whether the driver may try again. | MongoDB driver error | The verifier does not see the labels of the error; the test passes each kind. | issuance_admission::a_failed_write_keeps_its_kind
pub fn failed_write(error: IssuanceWriteError) -> (PhaseResult, WriteEnd) {
    match error {
        IssuanceWriteError::Custody(error) => (
            PhaseResult::WriteFailed { transient: false },
            IssuanceEnd::Custody(error),
        ),
        IssuanceWriteError::Driver(error) => {
            let transient = is_transient(&error);
            (
                PhaseResult::WriteFailed { transient },
                IssuanceEnd::Driver { transient, error },
            )
        }
    }
}

/// The operation as far as it decides whether it issues a credential.
// formal: no decision — Name the kind, the phase and the Sandbox of the operation.
fn issuing_operation<G>(
    sandbox: &Sandbox,
    authority: IssuanceAuthority<'_, G>,
) -> IssuingOperation {
    match authority {
        IssuanceAuthority::Create(ctx) => IssuingOperation::Create {
            kind: ctx.lease.op_kind,
            phase: ctx.lease.phase,
            same_sandbox: ctx.sandbox_id == sandbox.id,
            pending: sandbox.credential.pending.is_some(),
        },
        IssuanceAuthority::Revive(ctx) => IssuingOperation::Revive {
            kind: ctx.lease.op_kind,
            phase: ctx.lease.phase,
            same_sandbox: ctx.sandbox_id == sandbox.id,
        },
        IssuanceAuthority::Active(_) => IssuingOperation::Maintenance,
    }
}

/// Whether this is the issuance that the operation admits for the next credential of the Sandbox.
// formal: core — Compare each field of the issuance with its Sandbox and its operation. | Layer 2 Sandbox and key library | The Sandbox counts its next generation itself. | credential_issuance::admission_rules::issuance_admitted
pub fn request_admitted(
    sandbox: &Sandbox,
    intent: &CredentialIssuance,
    admitted: &AdmittedIssuance<'_>,
) -> bool {
    issuance_admitted(RequestedIssuance {
        sandboxes: (intent.sandbox_id.as_str(), sandbox.id.as_str()),
        owners: (intent.owner.as_str(), sandbox.owner.as_str()),
        operations: (&intent.operation_id, admitted.key.as_str()),
        holders: (&intent.original_holder, admitted.member),
        fences: (intent.original_fence, admitted.fence),
        generations: (intent.generation, sandbox.credential.next_generation()),
        managed: sandbox.credential.source.is_managed(),
        prepared: matches!(intent.identity, IssuanceIdentity::Prepared { .. }),
        state: intent.state,
    })
}

/// Whether the row of this Sandbox proves that no issuance was ever reserved for it.
// formal: core — Pass the counter as a signed integer of either width. | BSON | Any other stored value counts as an issuance. | credential_issuance::admission_rules::never_issued
pub fn has_never_issued(sandbox: &Document) -> bool {
    let counter = sandbox.get(ISSUANCE_COUNTER);
    never_issued(counter.is_some(), counter.and_then(integer))
}

/// The issuance as the debts and the takeover compare it.
// formal: core — Name each field of the issuance, with its request only if it recorded one. | Library strings | The state keeps its meaning by its rule; the test compares every field. | credential_issuance::admission_rules::recorded_mint_state
pub fn mint_intent(intent: &CredentialIssuance) -> MintIntent {
    MintIntent {
        sandbox_id: intent.sandbox_id.clone(),
        owner: intent.owner.clone(),
        operation_id: intent.operation_id.clone(),
        generation: intent.generation,
        prepared: match &intent.identity {
            IssuanceIdentity::Prepared {
                provider_identity,
                request_digest,
            } => Some(PreparedMintIdentity {
                provider_identity: provider_identity.clone(),
                request_digest: request_digest.clone(),
            }),
            IssuanceIdentity::LegacyUnobserved => None,
        },
        holder: intent.original_holder.clone(),
        fence: intent.original_fence,
        state: recorded_mint_state(intent.state),
    }
}

/// Select the Sandbox only while this Create still prepares it with the same credential.
// formal: blocked — Bind the phase of the Create, the owner, the whole credential and the deadline. | BSON and MongoDB clock | MongoDB compares the stored row; the test fixes the sent filter. | issuance_admission::each_operation_writes_only_the_sandbox_that_it_holds
fn create_condition(
    sandbox: &Sandbox,
    ctx: &OperationContext,
) -> Result<Document, CredentialCustodyError> {
    let phase = operation_phase_filter("provisioning", ctx, OpExecPhase::Executing, true)
        .map_err(unavailable)?;
    let credential = serialize_to_document(&sandbox.credential).map_err(unavailable)?;
    let held = doc! { "$expr": { "$and": [
        { "$eq": ["$owner", { "$literal": sandbox.owner.as_str() }] },
        { "$eq": ["$record.credential", { "$literal": credential }] },
    ] } };
    Ok(doc! { "$and": [phase, held, executing_before_deadline()] })
}

/// Select the Sandbox only while this Revive still renews the credential that it committed.
// formal: blocked — Bind the phase of the Revive, its committed renewal and the deadline. | BSON and MongoDB clock | MongoDB compares the stored row; the test fixes the sent filter. | issuance_admission::each_operation_writes_only_the_sandbox_that_it_holds
fn revive_condition(
    sandbox: &Sandbox,
    ctx: &OperationContext,
    generation: u64,
) -> Result<Document, CredentialCustodyError> {
    let phase = operation_phase_filter("reviving", ctx, OpExecPhase::Executing, true)
        .map_err(unavailable)?;
    let renewal =
        ReviveCredentialRenewal::custody_condition(sandbox, generation).map_err(unavailable)?;
    Ok(doc! { "$and": [phase, renewal, executing_before_deadline()] })
}

// formal: blocked — Keep the driver error apart from a refused transition. | MongoDB driver error | This function only names the two errors of the guarded write; the test passes both. | issuance_admission::each_owner_error_keeps_its_kind
pub fn guarded_write(error: GuardedWriteError) -> IssuanceWriteError {
    match error {
        GuardedWriteError::Mongo(error) => IssuanceWriteError::Driver(error),
        GuardedWriteError::Invalid(message) => IssuanceWriteError::Custody(unavailable(message)),
    }
}

// formal: blocked — Keep a damaged debt apart from a driver error and every other refusal. | MongoDB driver error | This function only names the errors of the settlement; the test passes each. | issuance_admission::each_owner_error_keeps_its_kind
pub fn settlement_error(error: ApplyError) -> IssuanceWriteError {
    match error {
        ApplyError::Driver(error) => IssuanceWriteError::Driver(error),
        ApplyError::Domain(SandboxStoreError::Corrupt(message)) => {
            IssuanceWriteError::Custody(CredentialCustodyError::Corrupt(message))
        }
        ApplyError::Domain(error) => IssuanceWriteError::Custody(unavailable(error)),
    }
}

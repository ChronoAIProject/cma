//! Bind bulk retirement planning to the existing custody and BSON codecs.

use std::collections::BTreeSet;

use cma_sandbox_ops::{
    outbox_retire_plan::{
        self, FreshGuardResolution, RetireDebtPlanContext, RetirementDebtPlanPort,
        RetirementPlanError,
    },
    outbox_retire_plan_rules::{
        ObservedMintGuard, RetirementMintTarget, RetirementOriginIdentity, RetirementPlanLink,
        RetirementResourceKind,
    },
};

use super::row_state::guard_resolution;
use super::settlement::prepared;
use super::writer::{require_lease, RETIRE_KIND};
use super::*;

pub(in crate::store) use cma_sandbox_ops::outbox_retire_plan::DebtWriteOp;

pub(in crate::store) struct PlannedGuardTransfer {
    pub group: RetireCredentialGroup,
    pub ops: Vec<DebtWriteOp>,
    pub inserted_keys: BTreeSet<String>,
}

impl OutboxDebtStore {
    // formal: no decision — Forward the prefetched custody to the retirement plan.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::store) fn plan_mint_guard_transfer_for_retirement(
        &self,
        guard: &GuardRef,
        retire: &Origin,
        targets: &[CredentialTarget],
        now_ms: i64,
        context: RetireDebtContext<'_>,
        seal: Option<impl FnOnce(Vec<CredentialTarget>) -> SealedCredentialAuthority>,
    ) -> Result<Option<PlannedGuardTransfer>, WriterError> {
        Ok(outbox_retire_plan::plan_mint_guard_transfer(
            &RetirementCodec,
            guard,
            retire,
            targets,
            now_ms,
            plan_context(context),
            seal,
        )?
        .map(|plan| PlannedGuardTransfer {
            group: RetireCredentialGroup { debts: plan.debts },
            ops: plan.ops,
            inserted_keys: plan.inserted_keys,
        }))
    }

    // formal: no decision — Forward the exact already-planned set and optional credential seal.
    pub(in crate::store) fn plan_pending_debts_for_retirement(
        &self,
        origin: &Origin,
        intents: &[PendingIntent],
        now_ms: i64,
        context: RetireDebtContext<'_>,
        already_planned: &BTreeSet<String>,
        seal: Option<impl FnOnce(Vec<CredentialTarget>) -> SealedCredentialAuthority>,
    ) -> Result<Option<Vec<DebtWriteOp>>, WriterError> {
        outbox_retire_plan::plan_pending_retirement(
            &RetirementCodec,
            origin,
            intents,
            now_ms,
            plan_context(context),
            already_planned,
            seal,
        )
    }
}

// formal: no decision — Project the prefetched BSON and key set without modification.
fn plan_context(context: RetireDebtContext<'_>) -> RetireDebtPlanContext<'_> {
    RetireDebtPlanContext {
        parent: context.parent,
        guard_row: context.guard_row,
        known_debt_ids: context.known_debt_ids,
    }
}

// formal: no decision — Borrow every source coordinate from the original typed resource.
pub(super) fn origin_identity(origin: &Origin) -> RetirementOriginIdentity<'_> {
    let kind = match &origin.resource {
        DebtResource::Sandbox(_) => RetirementResourceKind::Sandbox,
        DebtResource::Workspace(_) => RetirementResourceKind::Workspace,
        DebtResource::Agent(_) => RetirementResourceKind::Agent,
    };
    RetirementOriginIdentity {
        kind,
        resource: cma_sandbox_ops::outbox_shared_values::debt_resource_text(&origin.resource).0,
        sandbox: origin.sandbox_id.as_str(),
        owner: origin.owner_id.as_str(),
    }
}

// formal: no decision — Borrow each coordinate from the original typed Mint target.
pub(super) fn mint_projection(target: &CredentialTarget) -> Option<RetirementMintTarget<'_>> {
    match target {
        CredentialTarget::Mint {
            mint_op_id,
            provider_identity,
            request_digest,
        } => Some(RetirementMintTarget {
            operation: mint_op_id,
            provider: provider_identity,
            digest: request_digest,
        }),
        CredentialTarget::Key { .. } => None,
    }
}

struct RetirementCodec;

impl RetirementDebtPlanPort for RetirementCodec {
    type Origin = Origin;
    type Guard = GuardRef;
    type GuardState = Option<GuardResolution>;
    type Target = CredentialTarget;
    type Intent = PendingIntent;
    type Debt = DebtRef;
    type Authority = SealedCredentialAuthority;
    type Error = WriterError;

    // formal: no decision — Bind the original origin validation.
    fn validate_origin(&self, origin: &Origin) -> Result<(), WriterError> {
        origin.validate()
    }

    // formal: no decision — Borrow the exact typed resource and identity.
    fn identity<'a>(&self, origin: &'a Origin) -> RetirementOriginIdentity<'a> {
        origin_identity(origin)
    }

    // formal: no decision — Forward to the existing lease validation.
    fn lease(&self, parent: &Document, origin: &Origin) -> Result<(), WriterError> {
        super::fields::verify_origin_lease(parent, origin)
    }

    // formal: no decision — Require the same executing retirement lease.
    fn retirement_phase(&self, parent: &Document) -> Result<(), WriterError> {
        require_lease(parent, &["retiring"], RETIRE_KIND, "executing")
    }

    // formal: no decision — Borrow the original guard source.
    fn guard_origin<'a>(&self, guard: &'a GuardRef) -> &'a Origin {
        &guard.origin
    }

    // formal: no decision — Borrow the stored guard debt key.
    fn guard_debt_key<'a>(&self, guard: &'a GuardRef) -> &'a str {
        &guard.debt_key
    }

    // formal: no decision — Borrow the original mint key.
    fn guard_mint_key<'a>(&self, guard: &'a GuardRef) -> &'a str {
        guard.mint_key.as_str()
    }

    // formal: no decision — Supply the current writer fence.
    fn write_fence(&self, origin: &Origin) -> u64 {
        origin.write_fence
    }

    // formal: no decision — Preserve the operation and admitted fence in the original retirement link.
    fn link<'a>(&self, origin: &'a Origin) -> RetirementPlanLink<'a> {
        RetirementPlanLink {
            operation: &origin.op_id,
            fence: origin.op_fence,
        }
    }

    // formal: no decision — Forward the original BSON guard validation.
    fn guard_row(&self, guard: &GuardRef, row: &Document) -> Result<(), WriterError> {
        OutboxDebtStore::validate_guard_row(guard, row)
    }

    // formal: no decision — Bind each original credential debt reference.
    fn debt_reference(&self, origin: &Origin) -> DebtRef {
        origin.reference(CREDENTIAL)
    }

    // formal: no decision — Borrow the key from the original debt reference.
    fn reference_key<'a>(&self, debt: &'a DebtRef) -> &'a str {
        &debt.key
    }

    // formal: no decision — Decode the original reservation and bind its original mint key.
    fn original_mint(
        &self,
        row: &Document,
        guard: &GuardRef,
    ) -> Result<Option<CredentialTarget>, WriterError> {
        Ok(prepared(row)?.map(|identity| identity.target(guard.mint_key.as_str())))
    }

    // formal: no decision — Use the original stored status codec.
    fn original_status(&self, row: &Document) -> Result<OutboxStatus, WriterError> {
        status(row)
    }

    // formal: no decision — Use the original stored resolution codec.
    fn original_state(&self, row: &Document) -> Result<Option<GuardResolution>, WriterError> {
        guard_resolution(row)
    }

    // formal: no decision — Project the exact typed resolution and its optional retirement link.
    fn state<'a>(&self, resolution: &'a Option<GuardResolution>) -> ObservedMintGuard<'a> {
        match resolution {
            None => ObservedMintGuard::Unresolved,
            Some(GuardResolution::DispatchNeverReserved { retirement }) => {
                ObservedMintGuard::NeverReserved(retirement.as_ref().map(|link| {
                    RetirementPlanLink {
                        operation: &link.op_id,
                        fence: link.fence,
                    }
                }))
            }
            Some(GuardResolution::RollbackActivated) => ObservedMintGuard::RollbackActivated,
            Some(GuardResolution::GuardClearedOnSuccess) => ObservedMintGuard::ClearedOnSuccess,
            Some(GuardResolution::TransferredTo { .. }) => ObservedMintGuard::Transferred,
        }
    }

    // formal: no decision — Borrow every coordinate of an original mint target.
    fn mint_target<'a>(&self, target: &'a CredentialTarget) -> Option<RetirementMintTarget<'a>> {
        mint_projection(target)
    }

    // formal: no decision — Decode the original optional preemption marker.
    fn preempted(&self, parent: &Document) -> Result<bool, WriterError> {
        Ok(optional_document(parent, "retirement_preemption")?.is_some())
    }

    // formal: no decision — Construct the original successor BSON link.
    fn successor_link(
        &self,
        retirement: RetirementPlanLink<'_>,
        key: &str,
    ) -> Result<Document, WriterError> {
        Ok(doc! {"retirement": encode(&retire_link(retirement))?, "key": key})
    }

    // formal: no decision — Decode the original optional successor marker.
    fn existing_successor<'a>(
        &self,
        row: &'a Document,
    ) -> Result<Option<&'a Document>, WriterError> {
        optional_document(row, "retirement_successor")
    }

    // formal: no decision — Encode the original matched successor write.
    fn set_successor(&self, guard: &GuardRef, link: Document) -> Result<DebtWriteOp, WriterError> {
        let mut filter = guard.envelope()?;
        filter.extend(doc! {
            "status": SETTLED.as_str(),
            "guard_resolution": encode(&GuardResolution::GuardClearedOnSuccess)?,
            "retirement_successor": {"$exists": false},
        });
        Ok(DebtWriteOp::UpdateMatchedOne {
            filter,
            update: doc! {"$set": {"retirement_successor": link}},
        })
    }

    // formal: no decision — Encode the selected resolution and unchanged matched guard predicate.
    fn resolve_guard(
        &self,
        guard: &GuardRef,
        row: &Document,
        retirement: RetirementPlanLink<'_>,
        successor_key: &str,
        resolve: FreshGuardResolution,
    ) -> Result<DebtWriteOp, WriterError> {
        let retirement = retire_link(retirement);
        let resolution = match resolve {
            FreshGuardResolution::Transferred => GuardResolution::TransferredTo {
                retirement,
                successor_key: successor_key.to_owned(),
            },
            FreshGuardResolution::NeverReserved => GuardResolution::DispatchNeverReserved {
                retirement: Some(retirement),
            },
        };
        let mut filter = guard.envelope()?;
        filter.extend(doc! {
            "status": GUARD.as_str(),
            "guard_resolution": {"$exists": false},
            "prepared": row.get("prepared").cloned().unwrap_or_else(|| Bson::Document(doc! {"$exists": false})),
        });
        Ok(DebtWriteOp::UpdateMatchedOne {
            filter,
            update: doc! {"$set": {"status": SETTLED.as_str(), "guard_resolution": encode(&resolution)?}},
        })
    }

    // formal: no decision — Use the existing pending-debt authorization with its original origin.
    fn authorize(
        &self,
        parent: &Document,
        origin: &Origin,
        intent: &PendingIntent,
    ) -> Result<(), WriterError> {
        OutboxDebtStore::authorize_pending_intent(parent, &origin.resource, intent)
    }

    // formal: no decision — Project the original intent's durable effect kind.
    fn kind(&self, intent: &PendingIntent) -> CompensationDebtKind {
        match intent {
            PendingIntent::CredentialRevoke(_) => CREDENTIAL,
            PendingIntent::ChannelUnbind(_) => CompensationDebtKind::ChannelUnbind,
            PendingIntent::HomeStorageRelease(_)
            | PendingIntent::HomeReservationRelease(_)
            | PendingIntent::HomeReleaseGroup(_) => CompensationDebtKind::HomeStorageRelease,
        }
    }

    // formal: no decision — Derive the original debt key from the admitted origin.
    fn key(&self, origin: &Origin, kind: CompensationDebtKind) -> String {
        origin.debt_key(kind)
    }

    // formal: no decision — Wrap the selected exact credential targets.
    fn credential_intent(&self, targets: Vec<CredentialTarget>) -> PendingIntent {
        PendingIntent::CredentialRevoke(targets)
    }

    // formal: no decision — Bind the original pending debt encoder with its selected seal.
    fn pending_doc<F: FnOnce(Vec<CredentialTarget>) -> SealedCredentialAuthority>(
        &self,
        origin: &Origin,
        intent: &PendingIntent,
        source_guard: Option<&str>,
        now_ms: i64,
        seal: Option<F>,
    ) -> Result<Document, WriterError> {
        build_pending_doc(origin, intent, source_guard, now_ms, seal)
    }

    // formal: no decision — Render the selected original writer refusal.
    fn refuse(&self, error: RetirementPlanError) -> WriterError {
        match error {
            RetirementPlanError::InvalidResource => {
                WriterError::Invalid("sandbox aggregate origin")
            }
            RetirementPlanError::Superseded => WriterError::Superseded,
            RetirementPlanError::InvalidLineage => WriterError::Invalid("retiring guard lineage"),
            RetirementPlanError::Duplicate => WriterError::DuplicateConflict,
            RetirementPlanError::MissingSuccessfulMint => {
                WriterError::Invalid("successful mint identity")
            }
        }
    }
}

// formal: no decision — Construct the stored retirement link from the exact selected fields.
fn retire_link(retirement: RetirementPlanLink<'_>) -> RetireLink {
    RetireLink {
        op_id: retirement.operation.to_owned(),
        fence: retirement.fence,
    }
}

// formal: blocked — Encode the original BSON writer fields after the existing typed intent validation. | outbox_retire_plan::retirement_plan_admits_only_the_recorded_guard_and_fence
fn build_pending_doc(
    origin: &Origin,
    intent: &PendingIntent,
    source_guard: Option<&str>,
    now_ms: i64,
    seal_credential: Option<impl FnOnce(Vec<CredentialTarget>) -> SealedCredentialAuthority>,
) -> Result<Document, WriterError> {
    let mut envelope = if let Some(build) = seal_credential {
        let PendingIntent::CredentialRevoke(targets) = intent.clone().validated(origin)? else {
            return Err(WriterError::Invalid("sealed credential issuance authority"));
        };
        let authority = build(targets.clone());
        authority.validate(&origin.owner_id, &origin.sandbox_id, &targets)?;
        let encoded_targets = mongodb::bson::serialize_to_bson(&targets)
            .map_err(|_| WriterError::Invalid("target BSON"))?;
        let mut envelope = origin.envelope(CREDENTIAL)?;
        envelope.insert("payload", doc! {"targets": encoded_targets});
        envelope.insert(
            "source_guard",
            source_guard.map(Bson::from).unwrap_or(Bson::Null),
        );
        envelope.insert(CREDENTIAL_ISSUANCE_AUTHORITY, encode(&authority)?);
        envelope
    } else {
        let (kind, payload) = intent.immutable_payload(origin)?;
        let mut envelope = origin.envelope(kind)?;
        envelope.insert("payload", payload);
        envelope.insert(
            "source_guard",
            source_guard.map(Bson::from).unwrap_or(Bson::Null),
        );
        envelope
    };
    envelope.extend(doc! {
        "status": PENDING.as_str(),
        "created_at_ms": now_ms,
        "next_attempt_at_ms": now_ms,
        "attempts": 0_i64,
        "pending_activated_at_ms": now_ms,
    });
    Ok(envelope)
}

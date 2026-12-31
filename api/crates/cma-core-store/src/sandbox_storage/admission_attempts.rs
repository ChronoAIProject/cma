//! Repeated attempts of one Sandbox admission. A health probe may briefly hold a prepared Sandbox;
//! no transaction waits for it.

use std::time::Duration;

use cma_kit_mongo::transactions::is_transient;
use layer2_core::sandbox::store::{
    SandboxAdmission, SandboxAdmissionReplay, SandboxAdmissionResult, SandboxStoreError,
};
use layer2_core::sandbox::{Sandbox, SandboxEvent, SandboxOrigin};
use layer2_core::warm_pool::WarmPoolLane;
use layer2_core::SandboxId;
use mongodb::{
    bson::{doc, Document},
    error::Error,
    ClientSession,
};
use tokio::time::Instant;

use super::admission_replay::rules::{
    admission_replay_event, confirm_admission_event, confirm_admission_rows,
    prepared_machine_entry, prepared_refill_identity, sandbox_admission_attempt_available,
    sandbox_admission_retry_ms,
};
use super::event_records::{event_id, read_event};
use crate::sandbox_transactions::retirement_attempts::AttemptFuture;
use crate::transaction_terminal::publication::{
    commit_transaction, start_transaction, CommitOutcome,
};
use crate::transaction_terminal::GuardedTerminal as _;
use crate::work_schema::envelope::query;
use crate::workspace_admission_retry::rules::admission_retry_detail;
use crate::CoreStore;

pub mod rules;
use rules::{
    admission_attempt_end, admission_attempt_terms, admission_commit_step, first_health_request,
    prepared_lease_pause, refused_admission_step, serving_lane, settled_commit, AdmissionAttempt,
    AdmissionCommit, AdmissionStep, AttemptEnd, AttemptedAdmission, RefusedAdmission,
    SettledCommit, StoredAdmission,
};

/// Why an attempt did not write its Sandbox. `H` names a prepared Sandbox whose health proof is due.
pub enum AdmissionError<H> {
    Domain(SandboxStoreError),
    Driver(Error),
    /// Another attempt can succeed, although the driver does not call the error transient.
    Retry(Error),
    Duplicate,
    PreparedLeaseBusy(Option<H>),
}

/// What an attempt wrote, before its commit.
pub enum AdmissionReceipt {
    Created {
        sandbox: Sandbox,
        event: SandboxEvent,
        /// `hit`, or the reason why no prepared Sandbox was taken.
        prepared_outcome: &'static str,
    },
    Existing(Sandbox),
}

impl AdmissionReceipt {
    fn into_result(self) -> SandboxAdmissionResult {
        match self {
            Self::Created { sandbox, .. } => SandboxAdmissionResult::Created(sandbox),
            Self::Existing(sandbox) => SandboxAdmissionResult::Existing(sandbox),
        }
    }
}

/// How the commit of a prepared hit is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitProof {
    Confirmed,
    Reconciled,
}

/// A committed admission that took a prepared Sandbox.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreparedHit {
    pub operation_id: String,
    pub reservation_id: String,
    pub sandbox_id: String,
    pub lane: WarmPoolLane,
    pub proof: HitProof,
}

/// The decoders of the application for a stored Sandbox.
#[derive(Clone, Copy)]
pub struct AdmissionRows {
    pub replay: fn(&Document) -> Result<SandboxAdmissionReplay, SandboxStoreError>,
    pub sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
}

type Apply<C, H> = for<'a> fn(
    &'a C,
    &'a SandboxAdmission,
    &'a mut ClientSession,
    AdmissionAttempt,
) -> AttemptFuture<'a, AdmissionReceipt, AdmissionError<H>>;

/// The parts of an admission that the application holds. `C` is its store.
pub struct AdmissionParts<'c, C, H> {
    pub store: &'c C,
    /// Write the Sandbox in the open transaction.
    pub apply: Apply<C, H>,
    pub request_health: fn(&C, H),
    /// Tell the lane that a prepared Sandbox was taken.
    pub prepared_hit: fn(&C, PreparedHit),
    pub rows: AdmissionRows,
}

/// How a round of the loop ended, unless it ended the admission with an error.
enum Round<H> {
    Settled(SandboxAdmissionResult),
    Lost(Error),
    Busy(Option<H>),
}

/// The state between two rounds.
struct Tries {
    started: Instant,
    failures: usize,
    last: Option<String>,
    lease_waits: u32,
    health_requested: bool,
    delay: Duration,
}

impl Tries {
    fn new(started: Instant) -> Self {
        Self {
            started,
            failures: 0,
            last: None,
            lease_waits: 0,
            health_requested: false,
            delay: Duration::ZERO,
        }
    }

    fn lost(&mut self, error: &Error) {
        self.last = Some(error.to_string());
        self.failures += 1;
        let seed = uuid::Uuid::new_v4().as_u128() as u64;
        self.delay = Duration::from_millis(sandbox_admission_retry_ms(self.failures, seed));
    }

    fn busy<H>(&mut self, due: Option<H>) -> Option<H> {
        let request = first_health_request(due, self.health_requested);
        self.health_requested |= request.is_some();
        self.lease_waits += 1;
        self.delay = self.lease_pause();
        request
    }

    fn lease_pause(&self) -> Duration {
        Duration::from_nanos(prepared_lease_pause(self.elapsed()))
    }

    fn attempt(&self) -> AdmissionAttempt {
        admission_attempt_terms(self.elapsed(), self.failures)
    }

    fn elapsed(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_nanos()).unwrap_or(u64::MAX)
    }
}

impl CoreStore {
    /// Admit one Sandbox. Lost attempts are repeated, and a busy prepared Sandbox is waited for.
    pub async fn commit_sandbox_admission<C: Sync, H: Send>(
        &self,
        admission: &SandboxAdmission,
        parts: &AdmissionParts<'_, C, H>,
    ) -> Result<SandboxAdmissionResult, SandboxStoreError> {
        admission.validate()?;
        let mut tries = Tries::new(Instant::now());
        while sandbox_admission_attempt_available(tries.failures) {
            if !tries.delay.is_zero() {
                tokio::time::sleep(tries.delay).await;
            }
            let opened = self.sandboxes().client().start_session().await;
            let mut session = opened.map_err(unavailable)?;
            let round = self.admission_round(admission, parts, &mut session, &tries);
            match round.await? {
                Round::Settled(result) => return Ok(result),
                Round::Lost(error) => tries.lost(&error),
                Round::Busy(due) => {
                    if let Some(due) = tries.busy(due) {
                        (parts.request_health)(parts.store, due);
                    }
                }
            }
        }
        Err(exhausted(tries.last.as_deref()))
    }

    async fn admission_round<C: Sync, H: Send>(
        &self,
        admission: &SandboxAdmission,
        parts: &AdmissionParts<'_, C, H>,
        session: &mut ClientSession,
        tries: &Tries,
    ) -> Result<Round<H>, SandboxStoreError> {
        let attempted = attempted_admission(admission, parts, &mut *session, tries.attempt());
        match admission_attempt_end(attempted.await) {
            AttemptEnd::Commit(receipt) => {
                self.commit_round(admission, parts, session, tries, receipt)
                    .await
            }
            AttemptEnd::Refused { abort, error } => {
                if abort {
                    let _ = session.abort_guarded().await;
                }
                self.refused_round(admission, parts.rows, error).await
            }
        }
    }

    async fn refused_round<H>(
        &self,
        admission: &SandboxAdmission,
        rows: AdmissionRows,
        error: AdmissionError<H>,
    ) -> Result<Round<H>, SandboxStoreError> {
        match refused_admission_step(refused(error)) {
            AdmissionStep::Finish(refusal) => Err(refusal),
            AdmissionStep::Again(error) => Ok(Round::Lost(error)),
            AdmissionStep::Wait(due) => Ok(Round::Busy(due)),
            AdmissionStep::Unavailable(error) => Err(unavailable(error)),
            AdmissionStep::Replay => {
                let stored = self.read_sandbox_admission_replay(admission, query, rows.replay);
                let stored = stored.await?.ok_or(SandboxStoreError::Duplicate)?;
                Ok(Round::Settled(SandboxAdmissionResult::Existing(stored)))
            }
        }
    }

    async fn commit_round<C: Sync, H: Send>(
        &self,
        admission: &SandboxAdmission,
        parts: &AdmissionParts<'_, C, H>,
        session: &mut ClientSession,
        tries: &Tries,
        receipt: AdmissionReceipt,
    ) -> Result<Round<H>, SandboxStoreError> {
        let outcome: CommitOutcome = commit_transaction(session).await;
        match admission_commit_step(outcome) {
            AdmissionCommit::Again(error) => Ok(Round::Lost(error)),
            AdmissionCommit::Unavailable(error) => Err(unavailable(error)),
            AdmissionCommit::ReadBack(error) => {
                self.read_back_round(admission, parts, tries, receipt, error)
                    .await
            }
            AdmissionCommit::Created => {
                finish_admission(parts, &receipt, HitProof::Confirmed, tries);
                Ok(Round::Settled(receipt.into_result()))
            }
        }
    }

    async fn read_back_round<C: Sync, H: Send>(
        &self,
        admission: &SandboxAdmission,
        parts: &AdmissionParts<'_, C, H>,
        tries: &Tries,
        receipt: AdmissionReceipt,
        error: Error,
    ) -> Result<Round<H>, SandboxStoreError> {
        let read = self
            .stored_admission(admission, &receipt, parts.rows)
            .await?;
        match settled_commit(read, receipt, error) {
            SettledCommit::Created { stored, receipt } => {
                finish_admission(parts, &receipt, HitProof::Reconciled, tries);
                Ok(Round::Settled(SandboxAdmissionResult::Created(stored)))
            }
            SettledCommit::Existing(winner) => {
                let receipt = AdmissionReceipt::Existing(winner);
                finish_admission(parts, &receipt, HitProof::Reconciled, tries);
                Ok(Round::Settled(receipt.into_result()))
            }
            SettledCommit::Unknown(error) => Err(unknown_commit(&error)),
        }
    }

    /// Read what a commit without a reply has stored. `None` means that the rows do not prove it.
    pub async fn reconcile_sandbox_admission(
        &self,
        admission: &SandboxAdmission,
        receipt: &AdmissionReceipt,
        rows: AdmissionRows,
    ) -> Result<Option<SandboxAdmissionResult>, SandboxStoreError> {
        let stored = self.stored_admission(admission, receipt, rows).await?;
        Ok(stored.map(|stored| match stored {
            StoredAdmission::Own(sandbox) => SandboxAdmissionResult::Created(sandbox),
            StoredAdmission::Other(sandbox) => SandboxAdmissionResult::Existing(sandbox),
        }))
    }

    async fn stored_admission(
        &self,
        admission: &SandboxAdmission,
        receipt: &AdmissionReceipt,
        rows: AdmissionRows,
    ) -> Result<Option<StoredAdmission<Sandbox>>, SandboxStoreError> {
        let stored = self.read_sandbox_admission_replay(admission, query, rows.replay);
        match stored.await? {
            Some(current) => self.replayed_admission(current, receipt).await,
            None => self.written_admission(receipt, rows.sandbox).await,
        }
    }

    async fn replayed_admission(
        &self,
        current: Sandbox,
        receipt: &AdmissionReceipt,
    ) -> Result<Option<StoredAdmission<Sandbox>>, SandboxStoreError> {
        let created = match receipt {
            AdmissionReceipt::Created { sandbox, event, .. } => Some((sandbox.id.as_str(), event)),
            AdmissionReceipt::Existing(_) => None,
        };
        let Some(event) = admission_replay_event(current.id.as_str(), created) else {
            return Ok(Some(StoredAdmission::Other(current)));
        };
        let stored = self.created_event_stored(event).await?;
        Ok(stored.then_some(StoredAdmission::Own(current)))
    }

    async fn created_event_stored(&self, event: &SandboxEvent) -> Result<bool, SandboxStoreError> {
        let stored = self.first_event(&event.sandbox_id).await?;
        Ok(confirm_admission_event(
            stored.as_ref(),
            event,
            SandboxEvent::eq,
        ))
    }

    async fn written_admission(
        &self,
        receipt: &AdmissionReceipt,
        decode: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
    ) -> Result<Option<StoredAdmission<Sandbox>>, SandboxStoreError> {
        let AdmissionReceipt::Created { sandbox, event, .. } = receipt else {
            return Ok(None);
        };
        let sandboxes = self.sandboxes();
        let read = sandboxes.find_one(doc! { "_id": sandbox.id.as_str() });
        let row = read.await.map_err(unavailable)?;
        let stored_sandbox = row.as_ref().map(decode).transpose()?;
        let stored_event = self.first_event(&event.sandbox_id).await?;
        let written = confirm_admission_rows(
            stored_sandbox.as_ref(),
            sandbox,
            Sandbox::eq,
            stored_event.as_ref(),
            event,
            SandboxEvent::eq,
        );
        Ok(written.then(|| StoredAdmission::Own(sandbox.clone())))
    }

    async fn first_event(
        &self,
        sandbox: &SandboxId,
    ) -> Result<Option<SandboxEvent>, SandboxStoreError> {
        let events = self.sandbox_events();
        let read = events.find_one(doc! { "_id": event_id(sandbox, 1) });
        let row = read.await.map_err(unavailable)?;
        row.as_ref().map(read_event).transpose()
    }
}

/// Start a transaction and write the Sandbox in it.
async fn attempted_admission<C: Sync, H: Send>(
    admission: &SandboxAdmission,
    parts: &AdmissionParts<'_, C, H>,
    session: &mut ClientSession,
    attempt: AdmissionAttempt,
) -> AttemptedAdmission<AdmissionReceipt, AdmissionError<H>> {
    if let Err(error) = start_transaction(&mut *session).await {
        return AttemptedAdmission::NotStarted(AdmissionError::Driver(error));
    }
    match (parts.apply)(parts.store, admission, session, attempt).await {
        Ok(receipt) => AttemptedAdmission::Written(receipt),
        Err(error) => AttemptedAdmission::Refused(error),
    }
}

/// Report an admission that is known to be stored, and hand its prepared Sandbox over.
fn finish_admission<C, H>(
    parts: &AdmissionParts<'_, C, H>,
    receipt: &AdmissionReceipt,
    proof: HitProof,
    tries: &Tries,
) {
    report_admission(receipt, tries.started.elapsed(), tries.lease_waits);
    if let Some(hit) = prepared_hit(receipt, proof) {
        (parts.prepared_hit)(parts.store, hit);
    }
}

fn refused<H>(error: AdmissionError<H>) -> RefusedAdmission<SandboxStoreError, Error, H> {
    match error {
        AdmissionError::Domain(refusal) => RefusedAdmission::Refused(refusal),
        AdmissionError::Duplicate => RefusedAdmission::Duplicate,
        AdmissionError::PreparedLeaseBusy(due) => RefusedAdmission::LeaseBusy(due),
        AdmissionError::Retry(error) => RefusedAdmission::Repeat(error),
        AdmissionError::Driver(error) => RefusedAdmission::Driver {
            transient: is_transient(&error),
            error,
        },
    }
}

fn exhausted(last: Option<&str>) -> SandboxStoreError {
    let last = admission_retry_detail(last);
    SandboxStoreError::Unavailable(format!(
        "sandbox admission exhausted its retry budget: {last}"
    ))
}

fn unavailable(error: Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

fn unknown_commit(error: &Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(format!(
        "sandbox admission commit remained unknown: {error}"
    ))
}

/// The prepared Sandbox that this admission took. A miss or a replay took none.
fn prepared_hit(receipt: &AdmissionReceipt, proof: HitProof) -> Option<PreparedHit> {
    let AdmissionReceipt::Created {
        sandbox,
        prepared_outcome,
        ..
    } = receipt
    else {
        return None;
    };
    let operation_id = match &sandbox.origin {
        SandboxOrigin::Lifecycle { operation_id } => Some(operation_id.as_str()),
        SandboxOrigin::Trigger { .. } | SandboxOrigin::Manual => None,
    };
    let identity = prepared_refill_identity(operation_id, sandbox.id.as_str(), prepared_outcome)?;
    Some(PreparedHit {
        operation_id: identity.operation_id.to_owned(),
        reservation_id: identity.reservation_id.to_owned(),
        sandbox_id: identity.sandbox_id.to_owned(),
        lane: lane_of(sandbox),
        proof,
    })
}

fn lane_of(sandbox: &Sandbox) -> WarmPoolLane {
    let machine = machine_included(sandbox);
    serving_lane(machine, WarmPoolLane::Machine, WarmPoolLane::Agent)
}

/// Whether the Sandbox includes the Machine runtime. The Machine lane serves these.
fn machine_included(sandbox: &Sandbox) -> bool {
    for entry in &sandbox.profile.content.environment_variables {
        if prepared_machine_entry(&entry.name, &entry.value) {
            return true;
        }
    }
    false
}

fn report_admission(receipt: &AdmissionReceipt, elapsed: Duration, lease_waits: u32) {
    let (sandbox, outcome) = match receipt {
        AdmissionReceipt::Created {
            sandbox,
            prepared_outcome,
            ..
        } => (sandbox, *prepared_outcome),
        AdmissionReceipt::Existing(sandbox) => (sandbox, "replay"),
    };
    let class = if machine_included(sandbox) {
        "machine"
    } else {
        "plain"
    };
    let origin = match sandbox.origin {
        SandboxOrigin::Lifecycle { .. } => "lifecycle",
        SandboxOrigin::Trigger { .. } => "trigger",
        SandboxOrigin::Manual => "manual",
    };
    metrics::counter!("cma_native_prepared_admissions_total", "outcome" => outcome, "class" => class, "origin" => origin).increment(1);
    metrics::histogram!("cma_native_prepared_admission_seconds", "outcome" => outcome, "class" => class, "origin" => origin).record(elapsed.as_secs_f64());
    tracing::info!(outcome, class, origin, sandbox_id = %sandbox.id, prepared_lease_waits = lease_waits,
        admission_elapsed_ms = elapsed.as_millis(), "native prepared admission completed");
}

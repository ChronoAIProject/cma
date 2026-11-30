use super::admission::MemberPermit;
use super::{unavailable, MongoAgentOwnership, OwnershipError, OwnershipLease, OwnershipToken};
use crate::store::member_write_diagnostics::{hash, micros, next_id};
use layer2_core::agent_ownership::RenewalBatch;
use std::sync::Arc;
use tokio::{sync::oneshot, time::Instant};

pub(super) type ChallengeResult = Result<Option<OwnershipLease>, OwnershipError>;

pub(super) struct ChallengeTrace {
    pub(super) token: OwnershipToken,
    received_at: Instant,
    cutoff: Instant,
    id: u64,
}

impl ChallengeTrace {
    pub(super) fn new(token: &OwnershipToken, received_at: Instant, cutoff: Instant) -> Arc<Self> {
        let trace = Arc::new(Self {
            token: token.clone(),
            received_at,
            cutoff,
            id: next_id(),
        });
        trace.emit("queued", None);
        trace
    }

    pub(super) fn emit(&self, stage: &'static str, permit_id: Option<u64>) {
        let now = Instant::now();
        tracing::debug!(target: "cma_member_write", parent: None,
            challenge_id = self.id,
            agent_sha256 = %hash(self.token.agent_id.as_str()),
            member_sha256 = %hash(&self.token.instance_id),
            epoch = self.token.epoch,
            protocol = self.token.protocol,
            stage,
            permit_id,
            challenge_elapsed_us = micros(now.saturating_duration_since(self.received_at)),
            cutoff_remaining_us = micros(self.cutoff.saturating_duration_since(now)),
            "Manager challenge renewal"
        );
    }

    pub(super) fn is_live(&self, now: Instant) -> bool {
        self.received_at <= now && now < self.cutoff
    }
}

pub(super) struct ChallengeWaiter {
    pub(super) trace: Arc<ChallengeTrace>,
    pub(super) reply: oneshot::Sender<ChallengeResult>,
    batch_permit: Option<u64>,
}

impl ChallengeWaiter {
    pub(super) fn new(trace: Arc<ChallengeTrace>, reply: oneshot::Sender<ChallengeResult>) -> Self {
        Self {
            trace,
            reply,
            batch_permit: None,
        }
    }

    pub(super) fn dispatch(&mut self, permit_id: Option<u64>) {
        self.batch_permit = permit_id;
        self.trace.emit("batch_dispatch", permit_id);
    }

    pub(super) fn joined(&mut self, permit_id: Option<u64>) {
        self.batch_permit = permit_id;
        self.trace.emit("batch_granted", permit_id);
    }

    pub(super) fn finish(self, result: &Result<RenewalBatch, OwnershipError>) {
        if self.reply.is_closed() || !self.trace.is_live(Instant::now()) {
            self.trace.emit("detached", self.batch_permit);
            return;
        }
        let (outcome, response) = match result {
            Ok(RenewalBatch::Committed(leases)) => {
                match leases.iter().find(|lease| lease.token == self.trace.token) {
                    Some(lease) => ("committed", Ok(Some(lease.clone()))),
                    None => ("token_missing", Err(OwnershipError::Stale)),
                }
            }
            Ok(RenewalBatch::PartialMatchAborted) => ("partial_abort", Ok(None)),
            Err(error) => ("failed", Err(error.clone())),
        };
        self.trace.emit(outcome, self.batch_permit);
        let _ = self.reply.send(response);
    }
}

#[derive(Default)]
pub(super) enum RenewalRequest {
    #[default]
    Ordinary,
    Challenge(ChallengeWaiter),
    Batch(Arc<[OwnershipToken]>),
}

pub(super) enum ChallengeAdmission {
    Permit(Option<MemberPermit>),
    Shared(Option<OwnershipLease>),
}

impl MongoAgentOwnership {
    pub(super) async fn admit_challenge_renewal(
        &self,
        trace: &Arc<ChallengeTrace>,
        deadline: Instant,
    ) -> Result<ChallengeAdmission, OwnershipError> {
        let (reply, response) = oneshot::channel();
        let request = RenewalRequest::Challenge(ChallengeWaiter::new(trace.clone(), reply));
        tokio::select! {
            // When a singleton claims its own permit, removing its queue
            // entry closes the unused channel in the same poll.
            biased;
            permit = self.admit_member_request(
                &trace.token.instance_id, deadline, deadline, "renew", request,
            ) => {
                let permit = permit.map_err(unavailable)?;
                trace.emit("singleton_granted", permit.as_ref().and_then(MemberPermit::diagnostic_id));
                Ok(ChallengeAdmission::Permit(permit))
            }
            outcome = response => {
                if !trace.is_live(Instant::now()) {
                    return Err(unavailable("challenge renewal exceeded its deadline"));
                }
                let result = outcome.map_err(|_| unavailable("shared challenge renewal did not settle"))??;
                Ok(ChallengeAdmission::Shared(result))
            }
        }
    }
}

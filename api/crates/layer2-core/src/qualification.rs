//! Typed observations for non-default local qualification builds.

use crate::{
    agent_ownership::{
        qualification_owner_digest, OwnershipError, OwnershipLease, OwnershipToken, RenewalWindow,
        Settlement,
    },
    AgentId, OperationClaim,
};
use sha2::{Digest, Sha256};

pub use layer3_adapter::owner_protocol::RevokeQualificationFault;

pub trait ReceiverRevokeQualification: Send + Sync {
    fn consume(&self) -> Option<RevokeQualificationFault>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ControlOperation {
    Stop,
    Delete,
}

impl ControlOperation {
    fn name(self) -> &'static str {
        match self {
            Self::Stop => "stop",
            Self::Delete => "delete",
        }
    }
}

/// Immutable selector for one subject and original idempotency request.
/// Qualification transport receives only the versioned digest.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct ControlContext {
    digest: [u8; 32],
    agent_digest: [u8; 32],
}

impl ControlContext {
    pub fn from_digests(digest: [u8; 32], agent_digest: [u8; 32]) -> Self {
        Self {
            digest,
            agent_digest,
        }
    }

    pub fn digest(&self) -> [u8; 32] {
        self.digest
    }

    pub fn agent_digest(&self) -> [u8; 32] {
        self.agent_digest
    }

    /// The public handler supplies only its newly acquired claim.
    pub fn from_claim(
        operation: ControlOperation,
        agent: &AgentId,
        claim: &OperationClaim,
    ) -> Option<Self> {
        if claim.operation() != format!("agent:{}:{}", operation.name(), agent.as_str()) {
            return None;
        }
        let mut encoder = Sha256::new();
        encoder.update(b"cma-qualification/control-after-schedule/v1");
        for field in [
            claim.operation().as_bytes(),
            claim.subject().as_str().as_bytes(),
            claim.key().as_bytes(),
            claim.fingerprint(),
        ] {
            encoder.update((field.len() as u64).to_be_bytes());
            encoder.update(field);
        }
        Some(Self::from_digests(
            encoder.finalize().into(),
            agent_digest(agent),
        ))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScheduleEffect {
    Scheduled,
    Existing,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ControlSchedule {
    pub agent_revision: u64,
    pub effect: ScheduleEffect,
}

/// The existing local plan selects one boundary before the request is dispatched.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QualificationCheckpoint {
    Control(ControlOperation),
    Renewal { owner_digest: [u8; 32] },
    Handoff { owner_digest: [u8; 32] },
}

/// Input from the build-checked local plan. The transport owns expiry, one-use
/// registration and cleanup on disconnect.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QualificationScope {
    candidate_sha: String,
    context: ControlContext,
    checkpoint: QualificationCheckpoint,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OwnerObservation {
    pub digest: [u8; 32],
    pub epoch: u64,
}

impl From<&OwnershipToken> for OwnerObservation {
    fn from(token: &OwnershipToken) -> Self {
        Self {
            digest: qualification_owner_digest(token),
            epoch: token.epoch,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OwnershipRefusal {
    Stale,
    IncompatibleProtocol,
    Invalid,
    Unavailable,
}

impl From<&OwnershipError> for OwnershipRefusal {
    fn from(error: &OwnershipError) -> Self {
        match error {
            OwnershipError::Stale => Self::Stale,
            OwnershipError::IncompatibleProtocol => Self::IncompatibleProtocol,
            OwnershipError::Invalid(_) => Self::Invalid,
            OwnershipError::Unavailable(_) => Self::Unavailable,
        }
    }
}

/// The observed result at the selected boundary, with only bounded data from
/// the operation or ownership result.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QualificationOutcome {
    Control {
        operation: ControlOperation,
        schedule: ControlSchedule,
        owner: Option<OwnerObservation>,
    },
    Renewal {
        owner: OwnerObservation,
        result: Result<i64, OwnershipRefusal>,
    },
    Handoff {
        owner: OwnerObservation,
        result: Result<Settlement, OwnershipRefusal>,
    },
}

/// A `Some` observation records that the exact selected boundary was reached.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QualificationObservation {
    scope: QualificationScope,
    outcome: QualificationOutcome,
}

impl QualificationObservation {
    pub fn candidate_sha(&self) -> &str {
        &self.scope.candidate_sha
    }

    pub fn context(&self) -> ControlContext {
        self.scope.context
    }

    pub fn outcome(&self) -> QualificationOutcome {
        self.outcome
    }
}

impl QualificationScope {
    pub fn new(
        candidate_sha: &str,
        build_sha: &str,
        context: ControlContext,
        checkpoint: QualificationCheckpoint,
    ) -> Option<Self> {
        if candidate_sha != build_sha
            || candidate_sha.len() != 40
            || !candidate_sha
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return None;
        }
        Some(Self {
            candidate_sha: candidate_sha.to_owned(),
            context,
            checkpoint,
        })
    }

    /// Project the durable result supplied by the existing Stop/Delete hook.
    pub fn observe_schedule(
        &self,
        operation: ControlOperation,
        context: ControlContext,
        schedule: ControlSchedule,
        owner: Option<&OwnershipToken>,
    ) -> Option<QualificationObservation> {
        if self.checkpoint != QualificationCheckpoint::Control(operation)
            || self.context != context
            || owner.is_some_and(|token| agent_digest(&token.agent_id) != context.agent_digest())
        {
            return None;
        }
        Some(self.observation(QualificationOutcome::Control {
            operation,
            schedule,
            owner: owner.map(OwnerObservation::from),
        }))
    }

    /// Project the result of the exact captured renewal using its original
    /// validation window. A returned lease can still fail token or time checks.
    pub fn observe_renewal(
        &self,
        context: ControlContext,
        token: &OwnershipToken,
        window: RenewalWindow,
        result: &Result<OwnershipLease, OwnershipError>,
    ) -> Option<QualificationObservation> {
        let owner = OwnerObservation::from(token);
        if self.checkpoint
            != (QualificationCheckpoint::Renewal {
                owner_digest: owner.digest,
            })
            || self.context != context
            || agent_digest(&token.agent_id) != context.agent_digest()
        {
            return None;
        }
        let result = match result {
            Ok(lease) if window.accepts(token, lease) => Ok(lease.expires_at_ms),
            Ok(_) => Err(OwnershipRefusal::Invalid),
            Err(error) => Err(error.into()),
        };
        Some(self.observation(QualificationOutcome::Renewal { owner, result }))
    }

    /// Project the fenced settlement or refusal from the selected handoff.
    pub fn observe_handoff(
        &self,
        context: ControlContext,
        token: &OwnershipToken,
        result: &Result<Settlement, OwnershipError>,
    ) -> Option<QualificationObservation> {
        let owner = OwnerObservation::from(token);
        if self.checkpoint
            != (QualificationCheckpoint::Handoff {
                owner_digest: owner.digest,
            })
            || self.context != context
            || agent_digest(&token.agent_id) != context.agent_digest()
        {
            return None;
        }
        let result = result.as_ref().copied().map_err(OwnershipRefusal::from);
        Some(self.observation(QualificationOutcome::Handoff { owner, result }))
    }

    fn observation(&self, outcome: QualificationOutcome) -> QualificationObservation {
        QualificationObservation {
            scope: self.clone(),
            outcome,
        }
    }
}

/// Runs only after durable scheduling and before the existing completion path.
#[async_trait::async_trait]
pub trait ControlCheckpoint: Send + Sync {
    async fn after_schedule(&self, context: ControlContext, outcome: ControlSchedule);

    /// Supply the observed operation and its captured owner to the local plan
    /// while preserving the existing scheduling barrier for its callers.
    async fn after_durable_schedule(
        &self,
        _operation: ControlOperation,
        context: ControlContext,
        outcome: ControlSchedule,
        _owner: Option<&OwnershipToken>,
    ) {
        self.after_schedule(context, outcome).await;
    }
}

pub(crate) fn agent_digest(agent: &AgentId) -> [u8; 32] {
    let mut encoder = Sha256::new();
    encoder.update(b"cma-qualification/agent/v1\0");
    encoder.update(agent.as_str().as_bytes());
    encoder.finalize().into()
}

impl From<&crate::sandbox::store::AgentControlResult> for ControlSchedule {
    fn from(result: &crate::sandbox::store::AgentControlResult) -> Self {
        use crate::sandbox::store::AgentControlResult;
        Self {
            agent_revision: result.agent().revision,
            effect: match result {
                AgentControlResult::Scheduled(_) => ScheduleEffect::Scheduled,
                AgentControlResult::Existing(_) => ScheduleEffect::Existing,
            },
        }
    }
}

/// Instrument only an already captured local renewal invocation.
pub trait RenewalHook: Send + Sync {
    fn selected(&self, authority: &std::sync::Arc<crate::agent_ownership::Authority>) -> bool;

    fn take_renewal(
        &self,
        authority: &std::sync::Arc<crate::agent_ownership::Authority>,
        window: crate::agent_ownership::RenewalWindow,
    ) -> Option<RenewalAttempt>;
}

pub(crate) type RenewalResult =
    Result<crate::agent_ownership::OwnershipLease, crate::agent_ownership::OwnershipError>;

pub struct RenewalAttempt {
    pub(crate) write: std::pin::Pin<Box<dyn std::future::Future<Output = RenewalResult> + Send>>,
    pub(crate) waiter: RenewalWaiter,
}

impl RenewalAttempt {
    pub fn new(
        write: impl std::future::Future<Output = RenewalResult> + Send + 'static,
        on_caller_drop: impl FnOnce() + Send + 'static,
    ) -> Self {
        Self {
            write: Box::pin(write),
            waiter: RenewalWaiter(Some(Box::new(on_caller_drop))),
        }
    }
}

/// Dropping this waiter does not cancel or consume the store write.
pub(crate) struct RenewalWaiter(Option<Box<dyn FnOnce() + Send>>);

impl RenewalWaiter {
    pub(crate) async fn deliver(
        mut self,
        result: RenewalResult,
        window: crate::agent_ownership::RenewalWindow,
        token: &crate::agent_ownership::OwnershipToken,
    ) -> RenewalResult {
        if result
            .as_ref()
            .is_ok_and(|lease| window.accepts(token, lease))
        {
            std::future::pending::<()>().await;
        }
        self.0.take();
        result
    }
}

impl Drop for RenewalWaiter {
    fn drop(&mut self) {
        if let Some(on_caller_drop) = self.0.take() {
            on_caller_drop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUILD: &str = "0123456789012345678901234567890123456789";
    const OTHER_BUILD: &str = "abcdef0123456789012345678901234567890123";

    fn token(agent: &str, epoch: u64) -> OwnershipToken {
        OwnershipToken {
            agent_id: AgentId(agent.into()),
            instance_id: "member".into(),
            epoch,
            protocol: crate::agent_ownership::PROTOCOL_VERSION,
        }
    }

    #[test]
    fn only_the_selected_build_request_and_control_reach_the_observation() {
        let owner = token("selected", 7);
        let context = ControlContext::from_digests([1; 32], agent_digest(&owner.agent_id));
        let stop = QualificationCheckpoint::Control(ControlOperation::Stop);
        assert!(QualificationScope::new(BUILD, OTHER_BUILD, context, stop).is_none());
        assert!(QualificationScope::new("short", "short", context, stop).is_none());
        let scope = QualificationScope::new(BUILD, BUILD, context, stop).unwrap();
        let schedule = ControlSchedule {
            agent_revision: 13,
            effect: ScheduleEffect::Existing,
        };
        let other_request = ControlContext::from_digests([2; 32], context.agent_digest());
        assert!(scope
            .observe_schedule(ControlOperation::Stop, other_request, schedule, None)
            .is_none());
        assert!(scope
            .observe_schedule(ControlOperation::Delete, context, schedule, None)
            .is_none());
        assert!(scope
            .observe_schedule(
                ControlOperation::Stop,
                context,
                schedule,
                Some(&token("other", 7)),
            )
            .is_none());
        let reached = scope
            .observe_schedule(ControlOperation::Stop, context, schedule, Some(&owner))
            .unwrap();
        assert_eq!(reached.candidate_sha(), BUILD);
        assert_eq!(reached.context(), context);
        assert_eq!(
            reached.outcome(),
            QualificationOutcome::Control {
                operation: ControlOperation::Stop,
                schedule,
                owner: Some(OwnerObservation::from(&owner)),
            }
        );
    }

    #[test]
    fn handoff_records_the_original_owner_and_fenced_result() {
        let owner = token("selected", 7);
        let reply = Ok(Settlement::Superseded { newer_epoch: 8 });
        let context = ControlContext::from_digests([1; 32], agent_digest(&owner.agent_id));
        let selected_owner = OwnerObservation::from(&owner);
        let scope = QualificationScope::new(
            BUILD,
            BUILD,
            context,
            QualificationCheckpoint::Handoff {
                owner_digest: selected_owner.digest,
            },
        )
        .unwrap();
        assert!(scope
            .observe_handoff(context, &token("selected", 8), &reply)
            .is_none());
        let reached = scope.observe_handoff(context, &owner, &reply).unwrap();
        assert_eq!(
            reached.outcome(),
            QualificationOutcome::Handoff {
                owner: selected_owner,
                result: reply.as_ref().copied().map_err(OwnershipRefusal::from),
            }
        );
        let error = Err(OwnershipError::Unavailable("test detail".into()));
        let refused = scope.observe_handoff(context, &owner, &error).unwrap();
        assert_eq!(
            refused.outcome(),
            QualificationOutcome::Handoff {
                owner: selected_owner,
                result: Err(OwnershipRefusal::Unavailable),
            }
        );
    }
}

use super::*;
use crate::sandbox::worker::fenced_timeout::{Outcome, PhaseBError};
use layer2_core::sandbox::store::InMemorySandboxStore;
use std::time::SystemTime;

pub(in crate::sandbox::worker::lifecycle) struct FixturePermitStore<'a> {
    pub store: &'a InMemorySandboxStore,
    pub clock: &'a FixtureClock,
}

#[async_trait::async_trait]
impl RetainedTransitionPermitStore for FixturePermitStore<'_> {
    fn require_placement(&self, ctx: &OperationContext) -> Result<(), RetainedEffectError> {
        self.store
            .read_numbered_sandbox_execution(&ctx.sandbox_id, &ctx.lease, self.clock.now_ms())
            .map(|_| ())
            .ok_or(RetainedEffectError::CustodyLost)
    }
    async fn dispatched_boot(
        &self,
        _: &OperationContext,
    ) -> Result<Option<(String, String)>, SandboxStoreError> {
        // The ordinary fixture always reconciles the stored provider permit.
        Ok(None)
    }
    async fn scoped_replay(
        &self,
        ctx: &OperationContext,
        sandbox: &Sandbox,
        _: layer3_adapter::RuntimeTransitionAction,
    ) -> Result<Option<RuntimeTransitionPermit>, RetainedEffectError> {
        self.require_placement(ctx)?;
        self.store
            .numbered_retained_transition_permit(sandbox, &ctx.lease, self.clock.now_ms(), None)
            .map_err(super::super::support::retained_store_error)
    }
    async fn stopped_source(
        &self,
        ctx: &OperationContext,
        adapter: &dyn layer3_adapter::SandboxAdapter,
        adoption: &RuntimeAdoptionRequest,
    ) -> Result<Option<layer3_adapter::RetainedStartupPolicyPredecessor>, RetainedEffectError> {
        self.require_placement(ctx)?;
        let Some(policy) = adapter.retained_startup_policy() else {
            return Ok(None);
        };
        let observed = policy.inspect_retained_startup_policy(adoption).await?;
        self.require_placement(ctx)?;
        Ok(Some(observed))
    }
    async fn read_or_reserve(
        &self,
        ctx: &OperationContext,
        expected: &Sandbox,
        proposed: Option<&RuntimeTransitionPermit>,
    ) -> Result<Confirmed<Option<RuntimeTransitionPermit>>, SandboxStoreError> {
        match self.store.numbered_retained_transition_permit(
            expected,
            &ctx.lease,
            self.clock.now_ms(),
            proposed,
        ) {
            Ok(permit) => Ok(Confirmed::Replayed(permit)),
            Err(SandboxStoreError::Conflict | SandboxStoreError::NotFound) => {
                Ok(Confirmed::Superseded)
            }
            Err(error) => Err(error),
        }
    }
}

pub(in crate::sandbox::worker::lifecycle) struct FixtureClock {
    admitted_at: SystemTime,
    admitted_ms: i64,
    started: tokio::time::Instant,
}

impl FixtureClock {
    pub fn new(admitted_at: SystemTime) -> Result<Self, SandboxStoreError> {
        let admitted_ms = admitted_at
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()
            .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
            .ok_or(SandboxStoreError::InvalidTransaction(
                "invalid fixture clock",
            ))?;
        Ok(Self {
            admitted_at,
            admitted_ms,
            started: tokio::time::Instant::now(),
        })
    }

    pub fn now(&self) -> SystemTime {
        self.admitted_at + self.started.elapsed()
    }

    pub fn now_ms(&self) -> i64 {
        self.admitted_ms
            .saturating_add(i64::try_from(self.started.elapsed().as_millis()).unwrap_or(i64::MAX))
    }
}

pub(in crate::sandbox::worker::lifecycle) fn defer(
    store: &InMemorySandboxStore,
    claim: &OperationContext,
    now_ms: i64,
    error: PhaseBError,
) -> Result<Outcome, SandboxStoreError> {
    let marked = match error {
        PhaseBError::CustodyLost => return Ok(Outcome::StaleFence),
        PhaseBError::RetryAfter(delay) => {
            let ready_at_ms = now_ms
                .checked_add(i64::try_from(delay.as_millis()).map_err(|_| {
                    SandboxStoreError::InvalidTransaction("invalid fixture retry delay")
                })?)
                .ok_or(SandboxStoreError::InvalidTransaction(
                    "invalid fixture retry time",
                ))?;
            if ready_at_ms < claim.lease.deadline_at_ms {
                return store
                    .schedule_numbered_sandbox_retry(
                        &claim.sandbox_id,
                        &claim.lease,
                        claim.attempt,
                        now_ms,
                        ready_at_ms,
                    )
                    .map(|applied| {
                        if applied {
                            Outcome::RetryScheduled
                        } else {
                            Outcome::StaleFence
                        }
                    });
            }
            store.mark_numbered_sandbox_rollback(
                &claim.sandbox_id,
                &claim.lease,
                claim.attempt,
                now_ms,
            )?
        }
        PhaseBError::Fatal => store.mark_numbered_sandbox_rollback(
            &claim.sandbox_id,
            &claim.lease,
            claim.attempt,
            now_ms,
        )?,
    };
    Ok(if marked {
        Outcome::AwaitingQuiescence
    } else {
        Outcome::StaleFence
    })
}

use std::time::Duration;

use cma_kit_http::{
    cooldown::{CooldownRefusal, Cooldowns},
    stage::{finish_before, CompletionRefusal},
};

use super::budget::identity;
use super::*;

#[async_trait::async_trait]
pub(crate) trait SharedControlRate: Send + Sync {
    async fn charge(&self, key: &str, per_minute: u32, burst: u32) -> Result<Option<u64>, ()>;
}

#[async_trait::async_trait]
impl SharedControlRate for crate::store::request_limits::MongoRequestLimits {
    async fn charge(&self, key: &str, per_minute: u32, burst: u32) -> Result<Option<u64>, ()> {
        self.charge_with_burst(key, per_minute, burst, 1)
            .await
            .map_err(|_| ())
    }
}

#[async_trait::async_trait]
pub(crate) trait LifecycleAdmissionPolicy: Send + Sync {
    fn enabled(&self) -> bool;
    async fn admit(
        &self,
        caller: &str,
        target: &str,
        class: Class,
    ) -> Result<Option<StagePermit>, Refusal>;
}

pub(crate) struct Policy {
    config: ControlAdmissionConfig,
    resources: Arc<ResourceBudget>,
    store: Arc<dyn SharedControlRate>,
    clock: Arc<dyn AdmissionClock>,
    cooldowns: Cooldowns<[u8; 32], 2>,
}

impl Policy {
    #[cfg(test)]
    pub(super) fn resources(&self) -> &Arc<ResourceBudget> {
        &self.resources
    }
    pub(crate) fn new(
        config: ControlAdmissionConfig,
        store: Arc<dyn SharedControlRate>,
        clock: Arc<dyn AdmissionClock>,
    ) -> Self {
        Self {
            config,
            resources: ResourceBudget::new(config),
            store,
            clock,
            cooldowns: Cooldowns::new(config.max_callers),
        }
    }
}

#[async_trait::async_trait]
impl LifecycleAdmissionPolicy for Policy {
    fn enabled(&self) -> bool {
        self.config.enabled
    }

    async fn admit(
        &self,
        caller: &str,
        target: &str,
        class: Class,
    ) -> Result<Option<StagePermit>, Refusal> {
        if !self.config.enabled {
            return Ok(None);
        }
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        let permit = finish_before(deadline, self.resources.stage(caller, target, class, 1))
            .await
            .map_err(|error| match error {
                CompletionRefusal::Deadline => Refusal::Capacity,
                CompletionRefusal::Rejected(reason) => reason,
            })?;
        let now = self.clock.now();
        let caller = identity(caller);
        self.cooldowns
            .hold(caller, class.index(), now, Duration::from_secs(2))
            .map_err(|refusal| match refusal {
                CooldownRefusal::Limited(seconds) => Refusal::Caller(seconds),
                CooldownRefusal::Capacity => Refusal::Capacity,
            })?;
        let rate = match class {
            Class::Stop => self.config.stop_per_minute,
            Class::Delete => self.config.delete_per_minute,
        };
        let hash: String = caller.iter().map(|byte| format!("{byte:02x}")).collect();
        let key = format!("agent-control-v1:{}:{hash}", class.label());
        let store = self.store.clone();
        let burst = self.config.burst;
        let context = layer2_core::diagnostic_context::DiagnosticContext::current();
        let mut charging = tokio::spawn(layer1_public::request_custody::hold(context.scope(
            async move {
                let result = store.charge(&key, rate, burst).await;
                (result, permit)
            },
        )));
        let result = tokio::time::timeout_at(deadline, &mut charging).await;
        let (delay, outcome) = match result {
            Ok(Ok((Ok(None), permit))) => (
                Duration::from_millis(u64::from(60_000_u32.div_ceil(rate))),
                Ok(Some(permit)),
            ),
            Ok(Ok((Ok(Some(delay)), _permit))) => (
                Duration::from_secs(delay.clamp(1, 60)),
                Err(Refusal::Caller(delay.clamp(1, 60))),
            ),
            _ => {
                tracing::warn!(
                    class = class.label(),
                    "Lifecycle request budget unavailable"
                );
                (Duration::from_secs(1), Err(Refusal::Unavailable))
            }
        };
        self.cooldowns
            .update(&caller, class.index(), || self.clock.now() + delay);
        outcome
    }
}

#[cfg(test)]
mod tests;

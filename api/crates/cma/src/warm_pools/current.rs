//! Retire spare capacity without removing original pool or claimed-home authority.
use super::{NativeWarmPools, PoolTarget, WarmPoolError};
use layer3_adapter::{agent_sandbox::NativePoolControl, HomeVolumePolicy, RuntimeImage};

impl NativeWarmPools {
    pub(super) fn current_plan(&self, target: &PoolTarget) -> Result<bool, WarmPoolError> {
        let provider = self
            .adapter
            .native_pools()
            .ok_or(WarmPoolError::Unavailable)?;
        let home = self.home.as_ref().ok_or(WarmPoolError::Unavailable)?;
        let released = self.released_images();
        let image = if target.machine {
            let Some((image, _)) = released.machine else {
                return Ok(false);
            };
            // Desktop has exactly one deployment-selected immutable plan.
            if target.plan.spec.cold_canary
                || target.plan.spec.cpu_millis != self.default_capacity.cpu_millis
                || target.plan.spec.memory_mib != self.default_capacity.memory_mib
            {
                return Ok(false);
            }
            image
        } else {
            // Standard pools keep operator-configured custom sizes active, while
            // previously deployment-activated default sizes retire when default
            // capacity changes on the same image.
            if is_superseded_standard_default_size(target, self.default_capacity) {
                return Ok(false);
            }
            released.agent
        };
        current_plan(provider, &image, home, target)
    }
}

pub(super) fn is_superseded_standard_default_size(
    target: &PoolTarget,
    default_capacity: layer3_adapter::SandboxCapacity,
) -> bool {
    !target.machine
        && (target.activated_at.is_some() || target.agent_plan_activated_at.is_some())
        && (target.plan.spec.cpu_millis != default_capacity.cpu_millis
            || target.plan.spec.memory_mib != default_capacity.memory_mib)
}

pub(super) fn current_plan(
    provider: &dyn NativePoolControl,
    image: &RuntimeImage,
    home: &HomeVolumePolicy,
    target: &PoolTarget,
) -> Result<bool, WarmPoolError> {
    if &target.plan.spec.image != image || &target.plan.spec.home != home {
        return Ok(false);
    }
    let current = provider
        .plan(&target.plan.spec)
        .map_err(|_| WarmPoolError::Unavailable)?;
    Ok(current == target.plan)
}

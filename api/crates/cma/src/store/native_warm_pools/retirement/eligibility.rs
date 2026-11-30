use super::*;

pub(super) enum Owned {
    Unrelated,
    Blocked,
    Retained(Box<HomeVolumeAttachment>),
}

pub(super) fn owned_home(
    sandbox: &Sandbox,
    target: &PoolTarget,
    image: &str,
) -> Result<Owned, WarmPoolError> {
    // An unreleased or uncleaned superseded native home (or ambiguous pool
    // identity on it) retains live provider authority on its pool and must
    // block retirement before the provider marker is written, regardless of
    // the current home's pool or any parked runtime update.
    if superseded_home_blocks_target(sandbox, target)? {
        return Ok(Owned::Blocked);
    }
    let home = sandbox.lifecycle.home.as_deref();
    if home.is_some_and(|h| h.released) {
        return Ok(Owned::Unrelated);
    }
    // An incomplete initial allocation can have selected this pool without yet
    // recording its Claim. Until its home records the selected pool, its durable
    // Sandbox blocks every retirement. Once recorded, it blocks only that pool
    // (below): a single stuck installation must not keep every obsolete pool's
    // spare capacity running.
    if matches!(
        sandbox.status,
        SandboxStatus::Provisioning | SandboxStatus::Installing
    ) && home.is_none_or(|h| h.native_pool.is_none())
    {
        return Ok(Owned::Blocked);
    }
    // A settled non-native or ephemeral Sandbox (no native_pool allocation,
    // no active lifecycle operation that could allocate a home, no native-VCT
    // policy or superseded homes, and no blocking runtime update) never holds
    // a SandboxClaim, warm-pool Sandbox, or template-derived PVC.
    if is_settled_non_native(sandbox, target) {
        return Ok(Owned::Unrelated);
    }
    // Once a durable home has selected another non-canary pool, its image alone
    // does not reserve spare capacity from a superseded Standard or Desktop plan,
    // including after the image has subsequently promoted.
    if let Some(native) = home.and_then(|home| home.native_pool.as_ref()) {
        if !native.request.pool.spec.cold_canary
            && selected_other_pool(target, &native.request.pool)?
            && !runtime_update_blocks_target(sandbox, &target.plan.spec.image.uri)
        {
            return Ok(Owned::Unrelated);
        }
    }
    // A Failed or Retiring Sandbox whose native resources are already proven
    // absent (`native.cleaned`), or a Failed Sandbox that failed before
    // recording any Claim or adopted home, cannot consume a spare after the
    // pool is marked retiring and has no retained home to protect.
    if cleaned_or_unclaimed_terminal_native(sandbox, target)? {
        return Ok(Owned::Unrelated);
    }
    // A completed cold-canary home uses its own pool even when its image
    // matches an ordinary target. Keep the image fence for incomplete homes.
    if !target.plan.spec.cold_canary
        && home
            .and_then(|home| home.native_pool.as_ref())
            .is_some_and(|native| {
                let pool = &native.request.pool;
                pool.spec.cold_canary
                    && pool.config_sha256 != target.plan.config_sha256
                    && target
                        .binding
                        .as_ref()
                        .is_none_or(|binding| binding.uid != pool.uid && binding.name != pool.name)
                    && sandbox.profile.content.runtime_image.as_deref()
                        == Some(pool.spec.image.uri.as_str())
                    && sandbox
                        .retained_runtime_binding()
                        .is_some_and(|runtime| runtime.runtime_version == pool.spec.image.uri)
            })
        && settled_attachment(sandbox, None)?.is_some()
    {
        return Ok(Owned::Unrelated);
    }
    if sandbox
        .runtime
        .iter()
        .chain(sandbox.lifecycle.suspended_runtime.as_deref())
        .any(|r| r.runtime_version == target.plan.spec.image.uri)
        || runtime_update_blocks_target(sandbox, &target.plan.spec.image.uri)
    {
        return Ok(Owned::Blocked);
    }
    let Some(home) = home else {
        return Ok(Owned::Unrelated);
    };
    let Some(native) = &home.native_pool else {
        return Ok(Owned::Unrelated);
    };
    if native.request.pool.config_sha256 != target.plan.config_sha256 {
        return Ok(Owned::Unrelated);
    }
    if target.binding.as_ref() != Some(&native.request.pool) {
        return Err(WarmPoolError::Conflict);
    }
    if !matches!(
        sandbox.status,
        SandboxStatus::Active | SandboxStatus::Paused
    ) || sandbox.failure.is_some()
        || sandbox.lifecycle.operation.is_some()
        || sandbox
            .runtime_update_request()
            .is_some_and(|r| r.completed_at.is_none())
        || native.cleaned
        || native.cleanup.is_some()
        || native.claim.is_none()
        || native
            .request
            .pool
            .pod_policy
            .template_network_policy
            .is_some()
        || sandbox
            .retained_runtime_binding()
            .is_none_or(|r| r.runtime_version != image)
    {
        return Ok(Owned::Blocked);
    }
    home.attachment()
        .map(|home| Owned::Retained(Box::new(home)))
        .ok_or(WarmPoolError::Conflict)
}

fn is_settled_non_native(sandbox: &Sandbox, target: &PoolTarget) -> bool {
    if !matches!(
        sandbox.status,
        SandboxStatus::Active
            | SandboxStatus::Paused
            | SandboxStatus::Failed
            | SandboxStatus::Retiring
            | SandboxStatus::Retired
    ) || sandbox.lifecycle.operation.is_some()
        || !sandbox.lifecycle.superseded_homes.is_empty()
        || sandbox.lifecycle.home_restore.is_some()
        || runtime_update_blocks_target(sandbox, &target.plan.spec.image.uri)
    {
        return false;
    }
    match sandbox.lifecycle.home.as_deref() {
        None => true,
        Some(home) => {
            home.native_pool.is_none()
                && !home.request.policy.is_native_vct()
                && home
                    .receipt
                    .as_ref()
                    .is_none_or(|receipt| receipt.native_authority.is_none())
                && (home.receipt.is_some()
                    || matches!(
                        sandbox.status,
                        SandboxStatus::Failed | SandboxStatus::Retiring | SandboxStatus::Retired
                    ))
        }
    }
}

fn cleaned_or_unclaimed_terminal_native(
    sandbox: &Sandbox,
    target: &PoolTarget,
) -> Result<bool, WarmPoolError> {
    if sandbox.lifecycle.operation.is_some()
        || !sandbox.lifecycle.superseded_homes.is_empty()
        || sandbox.lifecycle.home_restore.is_some()
    {
        return Ok(false);
    }
    let Some(home) = sandbox.lifecycle.home.as_deref() else {
        return Ok(false);
    };
    let Some(native) = home.native_pool.as_deref() else {
        return Ok(false);
    };
    if native.request.pool.config_sha256 != target.plan.config_sha256 {
        return Ok(false);
    }
    match sandbox.status {
        SandboxStatus::Failed => {
            if sandbox
                .runtime_update_request()
                .is_some_and(|r| r.completed_at.is_none() && r.failure.is_none())
            {
                return Ok(false);
            }
            if target.binding.as_ref() != Some(&native.request.pool) {
                return Err(WarmPoolError::Conflict);
            }
            Ok(native.cleaned
                || (native.claim.is_none() && home.receipt.is_none() && native.cleanup.is_none()))
        }
        SandboxStatus::Retiring => {
            if sandbox.runtime.is_some() || sandbox.lifecycle.suspended_runtime.is_some() {
                return Ok(false);
            }
            if target.binding.as_ref() != Some(&native.request.pool) {
                return Err(WarmPoolError::Conflict);
            }
            Ok(native.cleaned)
        }
        _ => Ok(false),
    }
}

fn runtime_update_blocks_target(sandbox: &Sandbox, target_image: &str) -> bool {
    sandbox.runtime_update_request().is_some_and(|request| {
        request.completed_at.is_none()
            && request.target_version == target_image
            && !is_parked_failed_runtime_update(sandbox, request)
            && !is_cleaned_retiring_sandbox(sandbox)
    })
}

fn is_cleaned_retiring_sandbox(sandbox: &Sandbox) -> bool {
    sandbox.status == SandboxStatus::Retiring
        && sandbox.runtime.is_none()
        && sandbox.lifecycle.suspended_runtime.is_none()
        && sandbox.lifecycle.operation.is_none()
        && sandbox
            .lifecycle
            .home
            .as_deref()
            .and_then(|home| home.native_pool.as_deref())
            .is_some_and(|native| native.cleaned)
}

fn is_parked_failed_runtime_update(
    sandbox: &Sandbox,
    request: &layer2_core::sandbox::SandboxRuntimeUpdateRequest,
) -> bool {
    if request.completed_at.is_some()
        || request.failure.is_none()
        || sandbox.lifecycle.home_restore.is_some()
        || sandbox.work.step != layer2_core::sandbox::SandboxWorkStep::None
        || sandbox.work.lease.is_some()
        || matches!(
            sandbox.status,
            SandboxStatus::Provisioning | SandboxStatus::Installing
        )
    {
        return false;
    }
    sandbox.lifecycle.home.as_deref().is_some_and(|home| {
        !home.released
            && home.native_pool.as_deref().is_some_and(|native| {
                (native.cleaned
                    && sandbox.lifecycle.operation.is_none()
                    && matches!(
                        sandbox.status,
                        SandboxStatus::Failed | SandboxStatus::Retiring
                    ))
                    || (home.receipt.is_some()
                        && !native.cleaned
                        && native.cleanup.is_none()
                        && native.claim.is_some())
            })
    })
}

fn superseded_native_settled(
    old: &layer2_core::sandbox::SandboxHome,
    native: &layer2_core::sandbox::SandboxNativePool,
) -> Result<bool, WarmPoolError> {
    native
        .validate_for(&old.request)
        .map_err(|_| WarmPoolError::Conflict)?;
    if let Some(origin) = old
        .receipt
        .as_ref()
        .and_then(|receipt| receipt.native_authority.as_deref())
    {
        if origin.claim.request != native.request {
            return Err(WarmPoolError::Conflict);
        }
        if let Some(claim) = native.claim.as_ref() {
            if claim.uid != origin.claim.uid
                || claim.name != origin.claim.name
                || claim.sandbox_name != origin.claim.sandbox_name
            {
                return Err(WarmPoolError::Conflict);
            }
        }
    }
    if !(old.released && native.cleaned) {
        return Ok(false);
    }
    let Some(cleanup) = native.cleanup.as_ref() else {
        return Err(WarmPoolError::Conflict);
    };
    if let Some(origin) = old
        .receipt
        .as_ref()
        .and_then(|receipt| receipt.native_authority.as_deref())
    {
        let claim_matches = cleanup.claim.as_ref().is_some_and(|c| {
            c.request == origin.claim.request
                && c.uid == origin.claim.uid
                && c.name == origin.claim.name
                && (origin.claim.sandbox_name.is_none()
                    || c.sandbox_name == origin.claim.sandbox_name)
        });
        if !claim_matches {
            return Err(WarmPoolError::Conflict);
        }
    }
    Ok(true)
}

pub(super) fn superseded_home_blocks_target(
    sandbox: &Sandbox,
    target: &PoolTarget,
) -> Result<bool, WarmPoolError> {
    for entry in &sandbox.lifecycle.superseded_homes {
        let old = entry.home.as_ref();
        if let Some(native) = old.native_pool.as_deref() {
            if superseded_native_settled(old, native)? {
                continue;
            }
            if native.request.pool.config_sha256 == target.plan.config_sha256 {
                if target.binding.as_ref() != Some(&native.request.pool) {
                    return Err(WarmPoolError::Conflict);
                }
                return Ok(true);
            }
            let _ = selected_other_pool(target, &native.request.pool)?;
            continue;
        }
        if !old.released
            && (old.request.policy.is_native_vct()
                || old
                    .receipt
                    .as_ref()
                    .is_some_and(|receipt| receipt.native_authority.is_some()))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn selected_other_pool(
    target: &PoolTarget,
    pool: &NativePoolBinding,
) -> Result<bool, WarmPoolError> {
    if pool.config_sha256 == target.plan.config_sha256 {
        return Ok(false);
    }
    if target
        .binding
        .as_ref()
        .is_some_and(|binding| binding.uid == pool.uid || binding.name == pool.name)
    {
        return Err(WarmPoolError::Conflict);
    }
    Ok(true)
}

pub(super) fn warm_blocks(
    warm: &WarmSandbox,
    target: &PoolTarget,
    _image: &str,
) -> Result<bool, WarmPoolError> {
    if matches!(
        warm.state,
        WarmSandboxState::Claimed | WarmSandboxState::Retired
    ) {
        return Ok(false);
    }
    let native = warm
        .home
        .as_ref()
        .and_then(|home| home.native_pool.as_ref());
    if let Some(native) = native {
        if !native.request.pool.spec.cold_canary
            && selected_other_pool(target, &native.request.pool)?
        {
            return Ok(false);
        }
    }
    Ok(warm.plan.runtime_version == target.plan.spec.image.uri
        || native
            .is_some_and(|native| native.request.pool.config_sha256 == target.plan.config_sha256))
}

/// An adopted home cannot consume another spare. Its original definitions may
/// still be needed for recovery even when its runtime is failed or not upgraded.
pub(super) fn settled_native_home(
    sandbox: &Sandbox,
    target: &PoolTarget,
) -> Result<Option<HomeVolumeAttachment>, WarmPoolError> {
    settled_attachment(sandbox, Some(target))
}

fn settled_attachment(
    sandbox: &Sandbox,
    target: Option<&PoolTarget>,
) -> Result<Option<HomeVolumeAttachment>, WarmPoolError> {
    if !matches!(
        sandbox.status,
        SandboxStatus::Active | SandboxStatus::Paused | SandboxStatus::Failed
    ) || sandbox.lifecycle.operation.is_some()
        || sandbox
            .runtime_update_request()
            .is_some_and(|request| request.completed_at.is_none())
    {
        return Ok(None);
    }
    let Some(home) = sandbox.lifecycle.home.as_deref() else {
        return Ok(None);
    };
    let Some(native) = home.native_pool.as_deref() else {
        return Ok(None);
    };
    if let Some(target) = target {
        if native.request.pool.config_sha256 != target.plan.config_sha256 {
            return Ok(None);
        }
        if target.binding.as_ref() != Some(&native.request.pool) {
            return Err(WarmPoolError::Conflict);
        }
    }
    if native.cleaned || native.cleanup.is_some() {
        return Ok(None);
    }
    let Some(attachment) = home.attachment() else {
        return Ok(None);
    };
    let Some(origin) = attachment.receipt.native_authority.as_deref() else {
        return Ok(None);
    };
    // A persisted Claim alone can still be waiting for controller adoption.
    // Require the exact completed Claim/Sandbox/PVC attachment authority.
    attachment
        .validate_for(sandbox.id.as_str())
        .map_err(|_| WarmPoolError::Conflict)?;
    if native.claim.as_ref().is_none_or(|claim| {
        claim.request != origin.claim.request
            || claim.name != origin.claim.name
            || claim.uid != origin.claim.uid
            || claim.sandbox_name != origin.claim.sandbox_name
    }) || origin.claim.request != native.request
    {
        return Err(WarmPoolError::Conflict);
    }
    Ok(Some(attachment))
}

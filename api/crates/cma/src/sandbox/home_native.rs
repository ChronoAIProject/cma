//! Native home transitions are returned one at a time for the worker to commit.
use std::time::Duration;

use layer2_core::operation_keys::DeterministicKeyTree;
use layer2_core::sandbox::{SandboxHome, SandboxNativePool};
use layer3_adapter::agent_sandbox::NativePoolCleanup;
use layer3_adapter::agent_sandbox::{NativePoolClaim, NativePoolClaimRequest, NativePoolControl};
use layer3_adapter::{AdapterError, RuntimeProvisionRequest, SandboxAdapter};

pub(super) async fn reserve(
    adapter: &dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>,
    request: &RuntimeProvisionRequest,
    mut home: SandboxHome,
) -> Result<SandboxHome, AdapterError> {
    let sandbox = layer2_core::SandboxId(request.spec.sandbox_id.clone());
    if home.request.sandbox_id != sandbox.as_str() {
        return Err(rejected("home reservation names a different Sandbox"));
    }
    let request =
        request
            .clone()
            .with_native_allocation_key(DeterministicKeyTree::runtime_allocation_name(
                sandbox.as_str(),
            ));
    home.request = adapter
        .reserve_home_request(&request, &home.request)
        .await?;
    home.validate(&sandbox)
        .map_err(|error| AdapterError::Rejected(error.to_string()))?;
    let pool = adapter.select_native_pool(&request, &home.request).await?;
    if let Some(image) = &request.native_canary_image {
        if pool
            .as_ref()
            .is_none_or(|binding| !binding.spec.cold_canary || &binding.spec.image != image)
        {
            return Err(rejected(
                "canary Sandbox native pool does not match its exact image",
            ));
        }
    }
    if let Some(pool) = pool {
        home.native_pool = Some(Box::new(SandboxNativePool {
            request: NativePoolClaimRequest {
                pool,
                home: home.request.clone(),
                runtime_generation: request.generation,
            },
            claim: None,
            cleanup: None,
            cleaned: false,
        }));
        home.validate(&sandbox)
            .map_err(|error| AdapterError::Rejected(error.to_string()))?;
    }
    Ok(home)
}

tokio::task_local! {
    // Scoped to the exact initial Create Home step by its fenced worker.
    pub(super) static INITIAL_CREATE_ASSIGNMENT: bool;
    // Scoped to one fenced cold Create: its Claim carries the Sandbox's
    // deterministic allocation key, which a journaled Create requires.
    pub(super) static COLD_CREATE_ALLOCATION: ();
}

pub(super) async fn next(
    adapter: &dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>,
    current: &SandboxHome,
) -> Result<Option<SandboxHome>, AdapterError> {
    let native = current
        .native_pool
        .as_ref()
        .ok_or_else(|| rejected("native home has no reservation"))?;
    if native.cleaned || native.cleanup.is_some() {
        return Err(rejected("native home is already retiring"));
    }
    let pools = adapter
        .native_pools_for_home(&current.request)?
        .ok_or_else(|| rejected("native pool authority is unavailable"))?;
    let mut next = current.clone();
    let reservation = next.native_pool.as_mut().unwrap();
    match &native.claim {
        None => {
            let allocation =
                DeterministicKeyTree::runtime_allocation_name(&current.request.sandbox_id);
            let claim = if COLD_CREATE_ALLOCATION.try_with(|_| ()).is_ok() {
                pools.claim_named(&native.request, &allocation).await?
            } else {
                // Idle preparation is governed by its independent pool lease.
                pools.claim(&native.request).await?
            };
            reservation.claim = Some(claim);
        }
        Some(original) if original.sandbox_name.is_none() => {
            reservation.claim = Some(observe_assignment(pools, original).await?);
        }
        Some(original) => {
            let attachment = pools.adopt_home(original).await?;
            if attachment.request != current.request {
                return Err(rejected("native claim returned another home allocation"));
            }
            next.bind(attachment.receipt)
                .map_err(|error| rejected(&error.to_string()))?;
        }
    }
    next.validate(&layer2_core::SandboxId(current.request.sandbox_id.clone()))
        .map_err(|error| rejected(&error.to_string()))?;
    if let Some(claim) = next
        .native_pool
        .as_ref()
        .and_then(|pool| pool.claim.as_ref())
        .filter(|claim| {
            claim.sandbox_name.is_some()
                && claim.request.home.policy.is_native_vct()
                && native
                    .claim
                    .as_ref()
                    .is_none_or(|prior| prior.sandbox_name.is_none())
        })
    {
        tracing::info!(
            sandbox_id = %claim.request.home.sandbox_id,
            claim_uid = %claim.uid,
            runtime_generation = claim.request.runtime_generation,
            "Native Claim assignment observed"
        );
    }
    Ok(Some(next))
}

async fn observe_assignment(
    pools: &dyn NativePoolControl,
    original: &NativePoolClaim,
) -> Result<NativePoolClaim, AdapterError> {
    // The controller can assign warm capacity just after Claim creation. Observe
    // only this persisted receipt briefly before yielding to durable retry;
    // dependency and identity errors still leave immediately through `?`.
    let readiness = layer3_adapter::agent_sandbox::NativeReadinessObservation::default();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let initial_create = INITIAL_CREATE_ASSIGNMENT
        .try_with(|enabled| *enabled)
        .unwrap_or(false);
    tokio::time::timeout_at(deadline, async {
        let mut interval = Duration::from_millis(250);
        loop {
            let started = tokio::time::Instant::now();
            // A wake at the deadline must not dispatch another read and clear
            // Pending evidence without any remaining observation budget.
            if started >= deadline {
                return Err(readiness.timeout());
            }
            if let Some(assigned) = readiness
                .observe(async {
                    let assigned = pools.observe_claim(original).await?;
                    Ok(assigned.sandbox_name.is_some().then_some(assigned))
                })
                .await?
            {
                return Ok(assigned);
            }
            if initial_create {
                // The initial Create retry policy samples every 250 ms after a
                // completed Pending response, within the same five-second budget.
                tokio::time::sleep(Duration::from_millis(250)).await;
            } else {
                // Read latency consumes the interval. Slow reads never catch up.
                tokio::time::sleep_until(started + interval).await;
                interval = (interval * 2).min(Duration::from_secs(2));
            }
        }
    })
    .await
    .map_err(|_| readiness.timeout())?
}

pub(super) async fn next_cleanup(
    adapter: &dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>,
    current: &SandboxHome,
) -> Result<Option<SandboxHome>, AdapterError> {
    let Some(native) = &current.native_pool else {
        return Ok(None);
    };
    if native.cleaned {
        return Ok(None);
    }
    let pools = adapter
        .native_pools_for_home(&current.request)?
        .ok_or_else(|| rejected("native pool authority is unavailable"))?;
    let original = native.cleanup.clone().unwrap_or_else(|| NativePoolCleanup {
        request: native.request.clone(),
        claim: native.claim.clone(),
        members: Vec::new(),
    });
    let planned = pools.plan_cleanup(&original).await?;
    let mut next = current.clone();
    let reservation = next.native_pool.as_mut().unwrap();
    if native.cleanup.as_ref() != Some(&planned) {
        reservation.cleanup = Some(planned);
    } else {
        pools.cleanup(&planned).await?;
        reservation.cleaned = true;
    }
    Ok(Some(next))
}

fn rejected(message: &str) -> AdapterError {
    AdapterError::Rejected(message.into())
}

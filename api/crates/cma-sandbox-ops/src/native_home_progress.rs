//! Native home transitions are returned one at a time for the worker to commit.
use std::time::Duration;

use layer2_core::operation_keys::DeterministicKeyTree;
use layer2_core::sandbox::{SandboxHome, SandboxNativePool};
use layer3_adapter::agent_sandbox::NativePoolCleanup;
use layer3_adapter::agent_sandbox::{NativePoolClaim, NativePoolClaimRequest, NativePoolControl};
use layer3_adapter::{AdapterError, RuntimeProvisionRequest, SandboxAdapter};

use crate::native_home_progress_rules::{
    native_home_assigned_claim, native_home_assignment_event, native_home_canary_matches,
    native_home_claim, native_home_claim_name, native_home_cleanup_committed,
    native_home_cleanup_target, native_home_read_due, native_home_reservation,
    native_home_sandbox_matches, native_home_wait, NativeHomeClaim, NativeHomeReservationError,
    NativeHomeWait,
};
use crate::runtime_authority_fields::{
    native_home_cleanup_fields, native_home_image_fields, native_home_request_fields,
};
use crate::runtime_authority_rules::runtime_authority_fields_match;
use crate::worker::home::{cold_home_reservation, ColdHomeReservation};

// formal: blocked — Reserve and validate the original Home, then select and record its pool. | SandboxAdapter and SandboxHome | native_home_sandbox_matches and native_home_canary_matches | native_claim_cadence::native_home_canary_matches_exact_image_and_labels
pub async fn reserve(
    adapter: &dyn SandboxAdapter,
    request: &RuntimeProvisionRequest,
    mut home: SandboxHome,
) -> Result<SandboxHome, AdapterError> {
    let sandbox = layer2_core::SandboxId(request.spec.sandbox_id.clone());
    if !native_home_sandbox_matches(&home.request.sandbox_id, sandbox.as_str()) {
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
    let requested = request
        .native_canary_image
        .as_ref()
        .map(native_home_image_fields);
    let selected = requested.as_ref().and_then(|_| {
        pool.as_ref().map(|binding| {
            (
                binding.spec.cold_canary,
                native_home_image_fields(&binding.spec.image),
            )
        })
    });
    if !native_home_canary_matches(
        requested.as_deref(),
        selected
            .as_ref()
            .map(|(canary, fields)| (*canary, fields.as_slice())),
    ) {
        return Err(rejected(
            "canary Sandbox native pool does not match its exact image",
        ));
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
    pub static INITIAL_CREATE_ASSIGNMENT: bool;
    // Scoped to one fenced cold Create: its Claim carries the Sandbox's
    // deterministic allocation key, which a journaled Create requires.
    pub static COLD_CREATE_ALLOCATION: ();
}

// formal: blocked — Resolve the current Home's provider, apply the selected Claim effect, validate its result, and log any first native assignment. | NativePoolControl, SandboxHome and tracing | native_home_reservation, native_home_claim, native_home_claim_name, runtime_authority_fields_match and native_home_assignment_event | native_claim_cadence::native_home_assignment_keeps_scope_and_cadence
pub async fn next(
    adapter: &dyn SandboxAdapter,
    current: &SandboxHome,
) -> Result<Option<SandboxHome>, AdapterError> {
    let native = native_home_reservation(
        current
            .native_pool
            .as_deref()
            .map(|pool| (pool, pool.cleaned, pool.cleanup.is_some())),
    )
    .map_err(|error| match error {
        NativeHomeReservationError::Missing => rejected("native home has no reservation"),
        NativeHomeReservationError::Retiring => rejected("native home is already retiring"),
    })?;
    let pools = adapter
        .native_pools_for_home(&current.request)?
        .ok_or_else(|| rejected("native pool authority is unavailable"))?;
    let mut next = current.clone();
    let reservation = next.native_pool.as_mut().unwrap();
    match native_home_claim(
        native
            .claim
            .as_ref()
            .map(|claim| (claim, claim.sandbox_name.is_some())),
    ) {
        NativeHomeClaim::Create => {
            let allocation =
                DeterministicKeyTree::runtime_allocation_name(&current.request.sandbox_id);
            let cold_create = COLD_CREATE_ALLOCATION.try_with(|_| ()).is_ok();
            let claim = if let Some(name) = native_home_claim_name(&allocation, cold_create) {
                pools.claim_named(&native.request, name).await?
            } else {
                // Idle preparation is governed by its independent pool lease.
                pools.claim(&native.request).await?
            };
            reservation.claim = Some(claim);
        }
        NativeHomeClaim::Observe(original) => {
            reservation.claim = Some(observe_assignment(pools, original).await?);
        }
        NativeHomeClaim::Adopt(original) => {
            let attachment = pools.adopt_home(original).await?;
            if !runtime_authority_fields_match(
                &native_home_request_fields(&attachment.request),
                &native_home_request_fields(&current.request),
            ) {
                return Err(rejected("native claim returned another home allocation"));
            }
            next.bind(attachment.receipt)
                .map_err(|error| rejected(&error.to_string()))?;
        }
    }
    next.validate(&layer2_core::SandboxId(current.request.sandbox_id.clone()))
        .map_err(|error| rejected(&error.to_string()))?;
    let observed = next
        .native_pool
        .as_ref()
        .and_then(|pool| pool.claim.as_ref())
        .map(|claim| {
            (
                claim,
                claim.sandbox_name.is_some(),
                claim.request.home.policy.is_native_vct(),
            )
        });
    let prior_name = native
        .claim
        .as_ref()
        .and_then(|claim| claim.sandbox_name.as_deref());
    if let Some(claim) = native_home_assignment_event(observed, prior_name) {
        tracing::info!(
            sandbox_id = %claim.request.home.sandbox_id,
            claim_uid = %claim.uid,
            runtime_generation = claim.request.runtime_generation,
            "Native Claim assignment observed"
        );
    }
    Ok(Some(next))
}

// formal: blocked — Sample the existing Tokio clock, poll the recorded Claim, and wait at the selected cadence within the original budget. | tokio::time and NativeReadinessObservation | native_home_read_due, native_home_assigned_claim and native_home_wait | native_claim_cadence::native_home_assignment_keeps_scope_and_cadence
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
        let mut interval_ms = 250;
        loop {
            let started = tokio::time::Instant::now();
            // A wake at the deadline must not dispatch another read and clear
            // Pending evidence without any remaining observation budget.
            let remaining = deadline
                .checked_duration_since(started)
                .map(|remaining| remaining.as_nanos());
            if !native_home_read_due(remaining) {
                return Err(readiness.timeout());
            }
            if let Some(assigned) = readiness
                .observe(async {
                    let assigned = pools.observe_claim(original).await?;
                    let has_assignment = assigned.sandbox_name.is_some();
                    Ok(native_home_assigned_claim((assigned, has_assignment)))
                })
                .await?
            {
                return Ok(assigned);
            }
            match native_home_wait(initial_create, interval_ms) {
                NativeHomeWait::AfterResponse(delay_ms) => {
                    tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                }
                NativeHomeWait::FromStart { delay_ms, next_ms } => {
                    // Read latency consumes the interval. Slow reads never catch up.
                    tokio::time::sleep_until(started + Duration::from_millis(delay_ms)).await;
                    interval_ms = next_ms;
                }
            }
        }
    })
    .await
    .map_err(|_| readiness.timeout())?
}

// formal: blocked — Use the original provider to extend the durable plan before executing that same cleanup. | NativePoolControl and NativePoolCleanup | native_home_cleanup_target, cold_home_reservation and native_home_cleanup_committed | native_claim_cadence::native_home_authority_checks_the_original_request_and_cleanup
pub async fn next_cleanup(
    adapter: &dyn SandboxAdapter,
    current: &SandboxHome,
) -> Result<Option<SandboxHome>, AdapterError> {
    let Some(native) = native_home_cleanup_target(
        current
            .native_pool
            .as_deref()
            .map(|pool| (pool, pool.cleaned)),
    ) else {
        return Ok(None);
    };
    let pools = adapter
        .native_pools_for_home(&current.request)?
        .ok_or_else(|| rejected("native pool authority is unavailable"))?;
    let original = match cold_home_reservation(native.cleanup.as_ref()) {
        ColdHomeReservation::Keep(original) => original.clone(),
        ColdHomeReservation::Read => NativePoolCleanup {
            request: native.request.clone(),
            claim: native.claim.clone(),
            members: Vec::new(),
        },
    };
    let planned = pools.plan_cleanup(&original).await?;
    let mut next = current.clone();
    let reservation = next.native_pool.as_mut().unwrap();
    let retained = native.cleanup.as_ref().map(native_home_cleanup_fields);
    let planned_fields = native_home_cleanup_fields(&planned);
    if !native_home_cleanup_committed(retained.as_deref(), &planned_fields) {
        reservation.cleanup = Some(planned);
    } else {
        pools.cleanup(&planned).await?;
        reservation.cleaned = true;
    }
    Ok(Some(next))
}

// formal: no decision — Copy the provided message into the original provider rejection.
fn rejected(message: &str) -> AdapterError {
    AdapterError::Rejected(message.into())
}

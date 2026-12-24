//! Durable requests and receipts. Pending payloads are immutable across retries.
use super::*;
use layer2_core::operation_keys::{DerivedOpKey, DeterministicKeyTree};

mod to_cma_usage;
pub(super) use to_cma_usage::maximum_allocation;
pub(crate) use to_cma_usage::EvidenceInterval;
pub(crate) use to_cma_usage::EvidenceRequest;
pub(crate) use to_cma_usage::FundingError;
pub(crate) use to_cma_usage::FundingQuote;
pub(crate) use to_cma_usage::FundingWindow;
pub(crate) use to_cma_usage::ReserveRequest;
pub(crate) use to_cma_usage::RetainedWindow;
pub(crate) use to_cma_usage::SandboxBillingState;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct QuoteRequest {
    pub owner_id: String,
    pub sandbox_id: String,
    pub allocation: Allocation,
}

pub(super) fn seconds(now: SystemTime) -> u64 {
    now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

pub(super) fn generation(sandbox: &Sandbox) -> u64 {
    sandbox
        .lifecycle
        .runtime_provision
        .as_ref()
        .map(|r| r.generation)
        .or_else(|| {
            sandbox
                .runtime
                .as_ref()
                .and_then(|r| r.provision_generation)
        })
        .unwrap_or(sandbox.lifecycle.runtime_generation_high_water.max(1))
}

pub(super) fn validate_receipt(
    request: &ReserveRequest,
    receipt: &FundingWindow,
    previous: Option<&FundingWindow>,
) -> Result<(), FundingError> {
    let duration = receipt.covered_until.checked_sub(receipt.covered_from);
    if receipt.request_id != request.request_id
        || receipt.quote_id != request.quote_id
        || receipt.owner_id != request.owner_id
        || receipt.sandbox_id != request.sandbox_id
        || receipt.runtime_generation != request.runtime_generation
        || receipt.allocation != request.allocation
        || receipt.window_id.is_empty()
        || duration.is_none_or(|d| d == 0 || d > request.seconds)
        || previous.is_some_and(|p| {
            receipt.covered_from < p.covered_until
                || (p.runtime_generation == request.runtime_generation
                    && receipt.covered_from != p.covered_until)
        })
    {
        return Err(FundingError::Invalid(
            "receipt differs from persisted request or coverage".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reservation_slot_is_stable_after_reload_and_preserves_legacy_operation() {
        let legacy_operation = "2a26450a-2a30-4e86-a063-516d33e95077";
        let original: SandboxBillingState = serde_json::from_value(serde_json::json!({
            "sandbox_id": "sbx_funding_fixture",
            "owner_id": "fixture-owner",
            "revision": 1,
            "source_operation": "create:sbx_funding_fixture",
            "operation_id": legacy_operation,
            "runtime_generation": 1,
            "coverage_start": 0,
            "windows": [],
            "evidence_cursor": 0,
            "stopped": false,
            "retry_at": 0,
            "attempts": 0,
        }))
        .unwrap();
        for source_fence in [None, Some(1)] {
            let mut state = original.clone();
            state.source_fence = source_fence;
            let mut retry = state.clone();
            let first = state.reserve_window_id().unwrap();
            assert_eq!(first, retry.reserve_window_id().unwrap());
            assert_eq!(uuid::Uuid::parse_str(&first).unwrap().get_version_num(), 4);
            let stored = serde_json::to_value(&state).unwrap();
            let mut reloaded: SandboxBillingState = serde_json::from_value(stored).unwrap();
            assert_eq!(reloaded.operation_id, legacy_operation);
            assert_eq!(reloaded.source_fence, source_fence);
            assert_ne!(first, reloaded.reserve_window_id().unwrap());
        }
    }
}

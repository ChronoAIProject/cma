//! Durable requests and receipts. Pending payloads are immutable across retries.
use super::*;
use cma_operation_runner::fenced_timeout::provision_funding_identity_rules::{
    provision_funding_generation, provision_funding_maximum, provision_funding_reservation,
    provision_funding_source, FundingOperationSource, FundingReservationSource,
};
use layer2_core::operation_keys::{DerivedOpKey, DeterministicKeyTree};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum FundingError {
    #[error("Sandbox is outside paid admission")]
    NotEnrolled,
    #[error("prepaid funding temporarily unavailable: {0}")]
    Retryable(String),
    #[error("prepaid window not funded: {0}")]
    Unfunded(String),
    #[error("invalid prepaid funding contract: {0}")]
    Invalid(String),
    #[error("funding state changed; retry with current authority")]
    Conflict,
    #[error("prepaid producer rate limited; retry in {0} seconds")]
    RateLimited(u64),
    #[error("funding receipt not found")]
    NotFound,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FundingQuote {
    pub quote_id: String,
    pub owner_id: String,
    pub sandbox_id: String,
    pub maximum_allocation: Allocation,
    pub accept_before: u64,
    /// Retain the entire provider quote, including versioned price evidence.
    pub receipt: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FundingWindow {
    pub request_id: String,
    pub quote_id: String,
    pub window_id: String,
    pub owner_id: String,
    pub sandbox_id: String,
    pub runtime_generation: u64,
    pub allocation: Allocation,
    pub covered_from: u64,
    pub covered_until: u64,
    pub receipt: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct QuoteRequest {
    pub owner_id: String,
    pub sandbox_id: String,
    pub allocation: Allocation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ReserveRequest {
    pub request_id: String,
    pub quote_id: String,
    pub owner_id: String,
    pub sandbox_id: String,
    pub runtime_generation: u64,
    pub operation_id: String,
    pub previous_window_id: Option<String>,
    pub seconds: u64,
    pub allocation: Allocation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct EvidenceInterval {
    pub revision: u64,
    pub started_at: u64,
    pub ended_at: u64,
    pub allocation: Allocation,
    pub quantity: layer2_core::sandbox_usage::UsageTotals,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct EvidenceRequest {
    pub window_id: String,
    pub owner_id: String,
    pub sandbox_id: String,
    pub runtime_generation: u64,
    pub intervals: Vec<EvidenceInterval>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RetainedWindow {
    pub window: FundingWindow,
    pub evidence: Option<EvidenceRequest>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SandboxBillingState {
    pub sandbox_id: String,
    pub owner_id: String,
    /// Compare-and-swap version; every persisted change increments it.
    pub revision: u64,
    pub source_operation: String,
    /// Original admission fence. Old funding records retain their provider ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_fence: Option<u64>,
    pub operation_id: String,
    pub runtime_generation: u64,
    /// Last reservation slot issued for this funding generation.
    #[serde(default)]
    window_slot: u64,
    /// A confirmed exclusion pins this generation to the ordinary unbilled lifecycle.
    #[serde(default)]
    pub unbilled_generation: Option<u64>,
    pub quote: Option<FundingQuote>,
    pub pending: Option<ReserveRequest>,
    pub current: Option<FundingWindow>,
    pub coverage_start: u64,
    /// Ordered receipts, removed only after the exact frozen evidence is accepted.
    pub windows: Vec<RetainedWindow>,
    pub evidence_cursor: u64,
    /// Initial prospective enrollment may scan older retained history in bounded pages.
    #[serde(default)]
    pub evidence_scan_cursor: u64,
    #[serde(default)]
    pub retained_disk_gib: u32,
    pub stopped: bool,
    pub last_error: Option<String>,
    pub retry_at: u64,
    pub attempts: u32,
}

impl SandboxBillingState {
    pub fn new(sandbox: &Sandbox, generation: u64) -> Self {
        let (source_operation, source_fence) = source_operation(sandbox);
        let keys = DeterministicKeyTree::new(sandbox.id.as_str(), &source_operation, source_fence);
        Self {
            sandbox_id: sandbox.id.to_string(),
            owner_id: sandbox.owner.to_string(),
            revision: 0,
            source_operation,
            source_fence: Some(source_fence),
            operation_id: provider_uuid(keys.funding_operation_key(generation)),
            runtime_generation: generation,
            window_slot: 0,
            unbilled_generation: None,
            quote: None,
            pending: None,
            current: None,
            coverage_start: 0,
            windows: Vec::new(),
            evidence_cursor: 0,
            evidence_scan_cursor: 0,
            retained_disk_gib: maximum_allocation(sandbox).disk_gib,
            stopped: false,
            last_error: None,
            retry_at: 0,
            attempts: 0,
        }
    }

    pub(super) fn start_generation(&mut self, sandbox: &Sandbox, generation: u64) {
        let (source_operation, source_fence) = source_operation(sandbox);
        let keys = DeterministicKeyTree::new(sandbox.id.as_str(), &source_operation, source_fence);
        self.source_operation = source_operation;
        self.source_fence = Some(source_fence);
        self.operation_id = provider_uuid(keys.funding_operation_key(generation));
        self.runtime_generation = generation;
        self.window_slot = 0;
    }

    // formal: blocked — Render the existing provider reservation ID from the exact custody coordinates. | Provider UUID encoding | provision_funding_reservation requires a successor slot and preserves the original or historical fallback operation. | sandbox::funding::model::tests::reservation_slot_is_stable_after_reload_and_preserves_legacy_operation
    pub(super) fn reserve_window_id(&mut self) -> Result<String, FundingError> {
        let reservation = provision_funding_reservation(FundingReservationSource {
            slot: self.window_slot,
            funding_operation: &self.operation_id,
            source_operation: &self.source_operation,
            source_fence: self.source_fence,
        })
        .ok_or_else(|| FundingError::Invalid("reservation slot overflow".into()))?;
        self.window_slot = reservation.slot;
        let keys =
            DeterministicKeyTree::new(&self.sandbox_id, reservation.operation, reservation.fence);
        Ok(provider_uuid(keys.funding_reservation_key(
            self.runtime_generation,
            self.window_slot,
        )))
    }
}

pub(super) fn seconds(now: SystemTime) -> u64 {
    now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

// formal: blocked — Carry the original funding operation through new state and generation replacement. | Sandbox lease and initial key formatting | provision_funding_source preserves the retained operation and origin or selects the original initial marker. | sandbox::funding::model::tests::funding_state_keeps_originating_operation_and_home_capacity
fn source_operation(sandbox: &Sandbox) -> (String, u64) {
    let lease = sandbox
        .operation_lease()
        .map(|lease| (lease.op_id.as_str(), lease.originating_fence()));
    match provision_funding_source(sandbox.id.as_str(), lease) {
        FundingOperationSource::Lease(operation, fence) => (operation.to_owned(), fence),
        FundingOperationSource::Initial(sandbox_id, fence) => {
            (format!("{sandbox_id}:initial"), fence)
        }
    }
}

fn provider_uuid(key: DerivedOpKey) -> String {
    // The provider requires the version-4 bit pattern on the wire. The
    // remaining bits come from the deterministic funding key.
    let digest_prefix = uuid::Uuid::parse_str(&key.as_str()[..32]).expect("hexadecimal effect key");
    uuid::Builder::from_random_bytes(digest_prefix.into_bytes())
        .into_uuid()
        .to_string()
}

// formal: blocked — Read the original reserve and bound generation coordinates. | Concrete Sandbox model | provision_funding_generation selects generation from the original values. | sandbox::funding::tests::generation_change_waits_for_coverage_and_evidence_then_requotes
pub(super) fn generation(sandbox: &Sandbox) -> u64 {
    provision_funding_generation(
        sandbox
            .lifecycle
            .runtime_provision
            .as_ref()
            .map(|r| r.generation),
        sandbox
            .runtime
            .as_ref()
            .and_then(|r| r.provision_generation),
        sandbox.lifecycle.runtime_generation_high_water,
    )
}

// formal: blocked — Borrow admitted capacity and actual optional Home from the original Sandbox. | Concrete Sandbox model | provision_funding_maximum preserves compute and disk for the original quote. | sandbox::funding::model::tests::funding_state_keeps_originating_operation_and_home_capacity
pub(super) fn maximum_allocation(sandbox: &Sandbox) -> Allocation {
    let maximum = provision_funding_maximum(
        sandbox.profile.content.cpu_millis,
        sandbox.profile.content.memory_mib,
        sandbox
            .lifecycle
            .home
            .as_ref()
            .map(|home| home.request.policy.capacity_gib),
    );
    Allocation {
        running: maximum.running,
        cpu_millis: maximum.cpu_millis,
        memory_mib: maximum.memory_mib,
        disk_gib: maximum.disk_gib,
    }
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
    fn funding_state_keeps_originating_operation_and_home_capacity() {
        use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};

        let mut sandbox = super::super::tests::fixture::sandbox();
        assert_eq!(maximum_allocation(&sandbox).disk_gib, 64);
        let initial = SandboxBillingState::new(&sandbox, 1);
        assert_eq!(initial.source_operation, format!("{}:initial", sandbox.id));
        assert_eq!(initial.source_fence, Some(1));
        sandbox.lifecycle.home = None;
        assert_eq!(maximum_allocation(&sandbox).disk_gib, 0);
        let lease = ActiveOpLease::successor(
            None,
            "cold-funding-fixture".into(),
            MajorOpKind::ProvisionSandbox,
            "fixture-worker".into(),
            100,
        )
        .unwrap();
        let origin = lease.originating_fence();
        let successor = lease
            .take_over("fixture-successor".into(), lease.lease_until_ms)
            .unwrap();
        assert!(successor.op_fence > origin);
        sandbox.hydrate_operation_lease(Some(successor));
        let mut replacement = initial;
        replacement.start_generation(&sandbox, 2);
        assert_eq!(replacement.source_operation, "cold-funding-fixture");
        assert_eq!(replacement.source_fence, Some(origin));
        assert_eq!(replacement.runtime_generation, 2);
    }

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

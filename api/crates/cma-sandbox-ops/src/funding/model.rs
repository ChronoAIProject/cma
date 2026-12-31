//! Durable requests and receipts. Pending payloads are immutable across retries.
use super::*;
use layer2_core::operation_keys::{DerivedOpKey, DeterministicKeyTree};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum FundingError {
    #[cfg_attr(not(verus_keep_ghost), error("Sandbox is outside paid admission"))]
    NotEnrolled,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("prepaid funding temporarily unavailable: {0}")
    )]
    Retryable(String),
    #[cfg_attr(not(verus_keep_ghost), error("prepaid window not funded: {0}"))]
    Unfunded(String),
    #[cfg_attr(not(verus_keep_ghost), error("invalid prepaid funding contract: {0}"))]
    Invalid(String),
    #[cfg_attr(
        not(verus_keep_ghost),
        error("funding state changed; retry with current authority")
    )]
    Conflict,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("prepaid producer rate limited; retry in {0} seconds")
    )]
    RateLimited(u64),
    #[cfg_attr(not(verus_keep_ghost), error("funding receipt not found"))]
    NotFound,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FundingQuote {
    pub quote_id: String,
    pub owner_id: String,
    pub sandbox_id: String,
    pub maximum_allocation: Allocation,
    pub accept_before: u64,
    /// Retain the entire provider quote, including versioned price evidence.
    pub receipt: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FundingWindow {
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
pub struct QuoteRequest {
    pub owner_id: String,
    pub sandbox_id: String,
    pub allocation: Allocation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReserveRequest {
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
pub struct EvidenceInterval {
    pub revision: u64,
    pub started_at: u64,
    pub ended_at: u64,
    pub allocation: Allocation,
    pub quantity: layer2_core::sandbox_usage::UsageTotals,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceRequest {
    pub window_id: String,
    pub owner_id: String,
    pub sandbox_id: String,
    pub runtime_generation: u64,
    pub intervals: Vec<EvidenceInterval>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetainedWindow {
    pub window: FundingWindow,
    pub evidence: Option<EvidenceRequest>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxBillingState {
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
    // formal: blocked — Build the legacy record and opaque provider key from funding_generation_seed | funding_reconciliation::funding_identity_uses_the_originating_lease_or_initial_fallback
    pub fn new(sandbox: &Sandbox, generation: u64) -> Self {
        let seed = source_operation(sandbox, generation);
        let source_operation = format!("{}{}", seed.operation_prefix, seed.operation_suffix);
        let keys = DeterministicKeyTree::new(seed.sandbox, &source_operation, seed.fence);
        Self {
            sandbox_id: seed.sandbox.to_owned(),
            owner_id: seed.owner.to_owned(),
            revision: 0,
            source_operation,
            source_fence: Some(seed.fence),
            operation_id: provider_uuid(keys.funding_operation_key(seed.generation)),
            runtime_generation: seed.generation,
            window_slot: seed.slot,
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

    // formal: blocked — Re-key only the generation fields from funding_generation_seed using the opaque effect-key library | funding_ports::generation_change_waits_for_coverage_and_evidence_then_requotes
    pub(super) fn start_generation(&mut self, sandbox: &Sandbox, generation: u64) {
        let seed = source_operation(sandbox, generation);
        let source_operation = format!("{}{}", seed.operation_prefix, seed.operation_suffix);
        let keys = DeterministicKeyTree::new(seed.sandbox, &source_operation, seed.fence);
        self.source_operation = source_operation;
        self.source_fence = Some(seed.fence);
        self.operation_id = provider_uuid(keys.funding_operation_key(seed.generation));
        self.runtime_generation = seed.generation;
        self.window_slot = seed.slot;
    }

    // formal: blocked — Checked durable slot increment followed by deterministic operation-key and UUID library conversion | funding_ports::reservation_slot_is_stable_after_reload_and_preserves_legacy_operation
    pub(super) fn reserve_window_id(&mut self) -> Result<String, FundingError> {
        self.window_slot = funding_rules::reservation_slot(self.window_slot)
            .ok_or_else(|| FundingError::Invalid("reservation slot overflow".into()))?;
        let (source_operation, source_fence) = funding_rules::reservation_authority(
            &self.source_operation,
            self.source_fence,
            &self.operation_id,
        );
        let keys = DeterministicKeyTree::new(&self.sandbox_id, source_operation, source_fence);
        Ok(provider_uuid(keys.funding_reservation_key(
            self.runtime_generation,
            self.window_slot,
        )))
    }
}

// formal: blocked — SystemTime UNIX epoch conversion and pre-epoch fallback | funding_reconciliation::funding_state_and_deadline_stay_with_exact_runtime_incarnation
pub(super) fn seconds(now: SystemTime) -> u64 {
    now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

// formal: core — Project the exact Sandbox subject and stored lease through funding_generation_seed | funding_rules::funding_generation_seed
fn source_operation(
    sandbox: &Sandbox,
    generation: u64,
) -> funding_rules::FundingGenerationSeed<'_> {
    funding_rules::funding_generation_seed(
        sandbox.id.as_str(),
        sandbox.owner.as_str(),
        sandbox
            .operation_lease()
            .map(|lease| (lease.op_id.as_str(), lease.originating_fence())),
        generation,
    )
}

// formal: blocked — UUID parser and variant encoding use the exact key prefix from diagnostic_key_prefix | funding_ports::reserve_is_durable_idempotent_and_renews_only_at_boundary
fn provider_uuid(key: DerivedOpKey) -> String {
    // The provider requires the version-4 bit pattern on the wire. The
    // remaining bits come from the deterministic funding key.
    let prefix = crate::operation_rules::diagnostic_key_prefix(key.as_str().as_bytes())
        .expect("hexadecimal effect key");
    let digest_prefix = uuid::Uuid::try_parse_ascii(prefix).expect("hexadecimal effect key");
    uuid::Builder::from_random_bytes(digest_prefix.into_bytes())
        .into_uuid()
        .to_string()
}

// formal: core — Project optional reserved and bound generations and historical high-water mark | funding_rules::funding_generation
pub fn generation(sandbox: &Sandbox) -> u64 {
    funding_rules::funding_generation(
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

// formal: core — Project profile and Home fields into the proved allocation ceiling | funding_rules::maximum_funding_allocation
pub fn maximum_allocation(sandbox: &Sandbox) -> Allocation {
    let (running, cpu_millis, memory_mib, disk_gib) = funding_rules::maximum_funding_allocation(
        sandbox.profile.content.cpu_millis,
        sandbox.profile.content.memory_mib,
        sandbox
            .lifecycle
            .home
            .as_ref()
            .map(|home| home.request.policy.capacity_gib),
    );
    Allocation {
        running,
        cpu_millis,
        memory_mib,
        disk_gib,
    }
}

// formal: no decision — Project all four fields of the legacy allocation.
pub(super) fn allocation_coordinates(value: &Allocation) -> (bool, u32, u32, u32) {
    (
        value.running,
        value.cpu_millis,
        value.memory_mib,
        value.disk_gib,
    )
}

// formal: core — Project exact CPU, memory and disk values from legacy Allocation | funding_rules::funding_capacity
pub(super) fn allocation_within(request: &Allocation, covered: &Allocation) -> bool {
    funding_rules::funding_capacity(
        (request.cpu_millis, request.memory_mib, request.disk_gib),
        (covered.cpu_millis, covered.memory_mib, covered.disk_gib),
    )
}

// formal: core — Project durable request and receipt identities, both complete allocation tuples, predecessor and interval into the qualification; allocate the fixed error | funding_rules::funding_receipt
pub(super) fn validate_receipt(
    request: &ReserveRequest,
    receipt: &FundingWindow,
    previous: Option<&FundingWindow>,
) -> Result<(), FundingError> {
    if !funding_rules::funding_receipt(
        funding_rules::FundingTerms {
            request: &request.request_id,
            quote: &request.quote_id,
            owner: &request.owner_id,
            sandbox: &request.sandbox_id,
            generation: request.runtime_generation,
        },
        request.seconds,
        funding_rules::ReceiptTerms {
            identity: funding_rules::FundingTerms {
                request: &receipt.request_id,
                quote: &receipt.quote_id,
                owner: &receipt.owner_id,
                sandbox: &receipt.sandbox_id,
                generation: receipt.runtime_generation,
            },
            window: &receipt.window_id,
            from: receipt.covered_from,
            until: receipt.covered_until,
        },
        allocation_coordinates(&request.allocation),
        allocation_coordinates(&receipt.allocation),
        previous.map(|p| (p.runtime_generation, p.covered_until)),
    ) {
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

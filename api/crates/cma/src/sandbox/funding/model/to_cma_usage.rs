//! Definitions that move to `cma-usage`.

use super::*;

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
    pub(super) source_fence: Option<u64>,
    pub operation_id: String,
    pub runtime_generation: u64,
    /// Last reservation slot issued for this funding generation.
    #[serde(default)]
    pub(super) window_slot: u64,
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

    pub(in super::super) fn start_generation(&mut self, sandbox: &Sandbox, generation: u64) {
        let (source_operation, source_fence) = source_operation(sandbox);
        let keys = DeterministicKeyTree::new(sandbox.id.as_str(), &source_operation, source_fence);
        self.source_operation = source_operation;
        self.source_fence = Some(source_fence);
        self.operation_id = provider_uuid(keys.funding_operation_key(generation));
        self.runtime_generation = generation;
        self.window_slot = 0;
    }

    pub(in super::super) fn reserve_window_id(&mut self) -> Result<String, FundingError> {
        self.window_slot = self
            .window_slot
            .checked_add(1)
            .ok_or_else(|| FundingError::Invalid("reservation slot overflow".into()))?;
        let (source_operation, source_fence) = self
            .source_fence
            .map_or((self.operation_id.as_str(), 1), |fence| {
                (self.source_operation.as_str(), fence)
            });
        let keys = DeterministicKeyTree::new(&self.sandbox_id, source_operation, source_fence);
        Ok(provider_uuid(keys.funding_reservation_key(
            self.runtime_generation,
            self.window_slot,
        )))
    }
}

pub(super) fn source_operation(sandbox: &Sandbox) -> (String, u64) {
    if let Some(lease) = sandbox.operation_lease() {
        return (lease.op_id.clone(), lease.originating_fence());
    }
    (format!("{}:initial", sandbox.id), 1)
}

pub(super) fn provider_uuid(key: DerivedOpKey) -> String {
    // The provider requires the version-4 bit pattern on the wire. The
    // remaining bits come from the deterministic funding key.
    let digest_prefix = uuid::Uuid::parse_str(&key.as_str()[..32]).expect("hexadecimal effect key");
    uuid::Builder::from_random_bytes(digest_prefix.into_bytes())
        .into_uuid()
        .to_string()
}

pub(in super::super) fn maximum_allocation(sandbox: &Sandbox) -> Allocation {
    Allocation {
        running: true,
        cpu_millis: sandbox.profile.content.cpu_millis,
        memory_mib: sandbox.profile.content.memory_mib,
        disk_gib: sandbox
            .lifecycle
            .home
            .as_ref()
            .map_or(0, |h| h.request.policy.capacity_gib),
    }
}

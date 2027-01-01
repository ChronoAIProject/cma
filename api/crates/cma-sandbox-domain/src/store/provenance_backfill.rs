//! Internal port for recording provenance from retained creation evidence.

use cma_types::AgentId;

use super::SandboxStoreError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProvenanceBackfillOutcome {
    Recorded,
    Retained,
}

/// A bounded durable observation. Sweep completion does not prove a fixed cohort.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProvenanceBackfillProgress {
    Advanced,
    Busy,
    SweepFinished,
}

/// Internal migration port. It never grants caller access or changes aggregates.
#[async_trait::async_trait]
pub trait AgentProvenanceBackfillStore: Send + Sync {
    /// Atomically advance one observation when explicitly activated. None means
    /// this adapter has no activated durable progress. Errors never fall back.
    // formal: no decision — A store without durable progress reports none.
    async fn durable_provenance_backfill_step(
        &self,
        _worker: &str,
    ) -> Result<Option<ProvenanceBackfillProgress>, SandboxStoreError> {
        Ok(None)
    }

    /// Stable ID scan, bounded independently of missing/corrupt provenance rows.
    async fn scan_agent_provenance_backfill(
        &self,
        page: &super::PageRequest,
    ) -> Result<super::Page<AgentId>, SandboxStoreError>;

    /// Narrow a scanned page to Agent IDs that still lack a valid durable
    /// creation provenance record so idle sweeps avoid per-item no-op
    /// transactions. Stores without a batch filter retain all scanned IDs.
    // formal: no decision — A store without this filter keeps every ID.
    async fn filter_missing_provenance(
        &self,
        ids: Vec<AgentId>,
    ) -> Result<Vec<AgentId>, SandboxStoreError> {
        Ok(ids)
    }

    /// Capture only facts proved by the current retained creation evidence.
    /// Existing records are immutable. Missing/corrupt ancestry refuses insertion.
    async fn backfill_agent_provenance(
        &self,
        id: &AgentId,
    ) -> Result<ProvenanceBackfillOutcome, SandboxStoreError>;
}

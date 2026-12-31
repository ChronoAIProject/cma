//! Versioned archive payloads retain raw source columns, including NULL and
//! noncanonical JSON bytes. Decoding proves shape, never retirement eligibility.

use super::{
    invalid, validate, Auxiliary, Context, Operation, ResourceKey, Result, RuntimeConfig,
    SourceRow, BYTES,
};
use cma_runtime::ledger_format_checks::ledger_epoch;
use cma_runtime::retirement_evidence::{archive_row_room, legacy_row_width, raw_source_width};
use cma_runtime_wire::runtime_ledger_retirement::{
    ledger_retired_agent_key, ledger_retired_worktree_key,
};

// Earlier held preparations used numeric arrays. Retain their read budget;
// new writes must also fit SQLite's complete row, including keys and headers.
const _: () = assert!(BYTES == 2 * 1024 * 1024);

impl SourceRow {
    // formal: core — Charge the raw payload, serialized value and separately held keys before storing a row. | retirement_evidence::archive_row_room
    pub(crate) fn encode(&self, config: &RuntimeConfig) -> Result<Vec<u8>> {
        if !raw_source_width(self.bytes()) {
            return Err(invalid());
        }
        validate(config, self)?;
        let bytes = serde_json::to_vec(self).map_err(|_| invalid())?;
        let (scope, key) = self.key();
        // Two 64-byte digests, the integer kind and six SQLite serial/length
        // headers fit in 256 bytes; scope and source key are stored separately.
        if !archive_row_room(
            bytes.len(),
            scope.len(),
            key.len(),
            crate::ledger_storage::MAX_VALUE_BYTES as usize,
        ) {
            return Err(invalid());
        }
        Ok(bytes)
    }

    // formal: core — Apply both the legacy encoded cap and the decoded source cap before validation. | retirement_evidence::legacy_row_width
    pub(crate) fn decode(bytes: &[u8], config: &RuntimeConfig) -> Result<Self> {
        if !legacy_row_width(bytes.len()) {
            return Err(invalid());
        }
        let row: Self = serde_json::from_slice(bytes).map_err(|_| invalid())?;
        if !raw_source_width(row.bytes()) {
            return Err(invalid());
        }
        validate(config, &row)?;
        Ok(row)
    }

    pub(crate) fn ordering(&self) -> (u8, Vec<u8>, String) {
        let kind = match self {
            Self::Operation { .. } => 3,
            Self::Authority { .. } => 4,
            Self::Auxiliary(Auxiliary::Cleanup { .. }) => 5,
            Self::Auxiliary(Auxiliary::Scope { .. }) => 6,
            Self::Auxiliary(Auxiliary::Process { .. }) => 7,
        };
        let (scope, key) = self.key();
        (kind, scope.into(), key.into())
    }

    /// Scope counters are shared context, not independently retired resources.
    pub(crate) fn group(&self) -> Result<Option<String>> {
        Ok(Some(match self {
            Self::Operation { identity, .. } => {
                let op: Operation = serde_json::from_slice(identity).map_err(|_| invalid())?;
                crate::retirement_archive::group_key(&op)
            }
            Self::Authority { resource, .. }
            | Self::Auxiliary(Auxiliary::Cleanup { resource, .. }) => {
                match serde_json::from_str::<ResourceKey>(resource).map_err(|_| invalid())? {
                    ResourceKey::Worktree { workspace, name } => {
                        ledger_retired_worktree_key(&workspace, &name)
                    }
                    ResourceKey::AgentHome { agent_id }
                    | ResourceKey::AgentProcess { agent_id, .. }
                    | ResourceKey::AgentSkill { agent_id, .. } => {
                        ledger_retired_agent_key(&agent_id)
                    }
                }
            }
            Self::Auxiliary(Auxiliary::Process { agent, .. }) => ledger_retired_agent_key(agent),
            Self::Auxiliary(Auxiliary::Scope { .. }) => return Ok(None),
        }))
    }

    /// Every folded authority identity remains indexed, including the first
    /// Absent fence when it differs from the maximum retained Absent fence.
    pub(crate) fn operation_ids(&self) -> Result<Vec<String>> {
        match self {
            Self::Operation { id, .. } => Ok(vec![id.clone()]),
            Self::Authority { records, .. } => records
                .iter()
                .flatten()
                .map(|bytes| {
                    let record: crate::mutation_authority::Record =
                        serde_json::from_slice(bytes).map_err(|_| invalid())?;
                    Ok(record.operation().operation_id)
                })
                .collect(),
            Self::Auxiliary(_) => Ok(Vec::new()),
        }
    }
}

impl Context {
    // formal: core — Serialize a scoped context and limit its stored size. | retirement_evidence::raw_source_width
    pub(crate) fn encode(&self, config: &RuntimeConfig) -> Result<Vec<u8>> {
        self.scoped_config(config)?;
        let bytes = serde_json::to_vec(self).map_err(|_| invalid())?;
        if !raw_source_width(bytes.len()) {
            return Err(invalid());
        }
        Ok(bytes)
    }

    // formal: core — Check the context byte limit before decoding and validating against its retained generation. | retirement_evidence::raw_source_width
    pub(crate) fn decode(bytes: &[u8], config: &RuntimeConfig) -> Result<Self> {
        if !raw_source_width(bytes.len()) {
            return Err(invalid());
        }
        let context: Self = serde_json::from_slice(bytes).map_err(|_| invalid())?;
        context.scoped_config(config)?;
        Ok(context)
    }

    // formal: core — Decode the retained generation and require it at or below the current configuration. | ledger_format_checks::ledger_epoch
    pub(crate) fn scoped_config(&self, config: &RuntimeConfig) -> Result<RuntimeConfig> {
        let mut scoped = config.clone();
        scoped.generation = super::fence::decode(&self.generation)?;
        if !ledger_epoch(scoped.generation, config.generation) {
            return Err(invalid());
        }
        self.validate(&scoped)?;
        Ok(scoped)
    }
}

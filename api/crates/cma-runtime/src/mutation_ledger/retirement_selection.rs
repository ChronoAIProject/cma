//! Bounded, settled source selection from a verified retained archive.

use cma_runtime::retirement_evidence::{disappearance_pair, source_order};
use cma_runtime::retirement_guard::{
    charge_source, classify_group, debit_counters, selectable_row, selection_sealed,
    selection_size, snapshot_subject, GroupRelation, ReadLimit,
};
use cma_runtime::retirement_walk::{resource_scope, selection_size_limit};
use cma_runtime_wire::runtime_ledger_retirement::{
    RuntimeLedgerRetirementSnapshot, MAX_LEDGER_RETIREMENT_SNAPSHOT_BYTES,
};

use super::{
    invalid, validate, Auxiliary, Context, Operation, ResourceKey, Result, RuntimeConfig, Sha256,
    SourceRow,
};
use crate::mutation_authority::{Disposition, Record as Authority};
use crate::retirement_archive::GroupProof;
use sha2::Digest;
use std::collections::BTreeSet;

pub(crate) const MAX_ROWS: usize = 16_384;
pub(crate) const MAX_BYTES: usize = 32 * 1024 * 1024;
type Resource = (u64, ResourceKey);

pub(crate) struct Selection {
    pub(super) proof: GroupProof,
    pub(super) context: Context,
    pub(super) rows: Vec<SourceRow>,
    pub(super) operations: i64,
    pub(super) authority: i64,
    pub(super) cleanup: i64,
    pub(super) group_digest: String,
    pub(super) worktrees: BTreeSet<(String, String)>,
}

impl Selection {
    /// The archive owner must verify durable payloads and every replay index
    /// before constructing this selection. Observation is not writer exclusion.
    // formal: core — Decode and validate the pinned wire observation before checking its source and the exact deletion key. | retirement_guard::snapshot_subject
    pub(crate) fn new(
        config: &RuntimeConfig,
        proof: GroupProof,
        context: Context,
        rows: Vec<SourceRow>,
        observation: &[u8],
    ) -> Result<Self> {
        context.validate(config)?;
        if !selection_size_limit(observation.len(), MAX_LEDGER_RETIREMENT_SNAPSHOT_BYTES)
            || !cma_runtime::enforcement::exact_bytes(
                format!("{:x}", Sha256::digest(observation)).as_bytes(),
                proof.observation_sha256.as_bytes(),
            )
        {
            return Err(invalid());
        }
        let observed: RuntimeLedgerRetirementSnapshot =
            serde_json::from_slice(observation).map_err(|_| invalid())?;
        if !observed.validate()
            || !snapshot_subject(
                &observed.sandbox_id,
                &config.sandbox_id,
                &observed.home_identity,
                config.home_identity.as_deref(),
                observed.generation,
                config.generation,
                &observed.removed_worktrees,
                &observed.deleted_agents,
                &proof.key,
            )
        {
            return Err(invalid());
        }
        Self::validated_rows(config, proof, context, rows)
    }

    /// Bounded group authority keeps its own protocol and exact evidence hash.
    /// It is never relabelled as a whole-Sandbox retirement snapshot.
    pub(crate) fn collected(
        config: &RuntimeConfig,
        proof: GroupProof,
        context: Context,
        rows: Vec<SourceRow>,
        evidence: &crate::ledger_reclamation::CollectionEvidence,
    ) -> Result<Self> {
        context.validate(config)?;
        evidence.validate_source(config, &proof, context.revision()?)?;
        Self::validated_rows(config, proof, context, rows)
    }

    fn validated_rows(
        config: &RuntimeConfig,
        proof: GroupProof,
        context: Context,
        rows: Vec<SourceRow>,
    ) -> Result<Self> {
        if !selection_size(rows.len(), proof.records) {
            return Err(invalid());
        }
        let mut result = Self {
            proof,
            context,
            rows,
            operations: 0,
            authority: 0,
            cleanup: 0,
            group_digest: String::new(),
            worktrees: BTreeSet::new(),
        };
        let mut resources = BTreeSet::<Resource>::new();
        let mut absent = BTreeSet::new();
        let mut completed = BTreeSet::new();
        let mut digest = Sha256::new();
        let mut full = Sha256::new();
        result.context.hash_into(&mut full);
        let mut bytes = result.context.bytes();
        let mut previous: Option<(u8, Vec<u8>, String)> = None;
        for row in &result.rows {
            bytes =
                charge_source(ReadLimit::Selection, 0, bytes, row.bytes()).ok_or_else(invalid)?;
            validate(config, row)?;
            let ordering = row.ordering();
            if previous.as_ref().is_some_and(|prior| {
                !source_order(
                    (prior.0, &prior.1, prior.2.as_bytes()),
                    (ordering.0, &ordering.1, ordering.2.as_bytes()),
                )
            }) {
                return Err(invalid());
            }
            previous = Some(ordering);
            row.hash_into(&mut full);
            match classify_group(row.group()?.as_deref(), &result.proof.key) {
                GroupRelation::Selected => row.hash_into(&mut digest),
                GroupRelation::Unrelated => return Err(invalid()),
                GroupRelation::Shared => {}
            }
            let scope = u64::from_be_bytes(row.key().0.try_into().map_err(|_| invalid())?);
            if !selectable_row(row.source_kind()) {
                return Err(invalid());
            }
            match row {
                SourceRow::Operation { identity, .. } => {
                    let op: Operation = serde_json::from_slice(identity).map_err(|_| invalid())?;
                    let (resource, disposition) =
                        crate::mutation_authority::resource_operation(&op);
                    resources.insert((scope, resource.clone()));
                    if disposition == Disposition::Absent {
                        completed.insert((scope, resource));
                    }
                    result.operations += 1;
                }
                SourceRow::Authority {
                    resource, records, ..
                } => {
                    let resource: ResourceKey =
                        serde_json::from_str(resource).map_err(|_| invalid())?;
                    if let ResourceKey::Worktree { workspace, name } = &resource {
                        result.worktrees.insert((workspace.clone(), name.clone()));
                    }
                    resources.insert((scope, resource.clone()));
                    for bytes in records.iter().flatten() {
                        let record: Authority =
                            serde_json::from_slice(bytes).map_err(|_| invalid())?;
                        if record.disposition == Disposition::Absent {
                            absent.insert((scope, resource.clone()));
                        }
                    }
                    result.authority += 1;
                }
                SourceRow::Auxiliary(Auxiliary::Cleanup { resource, .. }) => {
                    resources.insert((
                        scope,
                        serde_json::from_str(resource).map_err(|_| invalid())?,
                    ));
                    result.cleanup += 1;
                }
                SourceRow::Auxiliary(Auxiliary::Process { .. }) => return Err(invalid()),
                // Shared generation counters are checked but never removed.
                SourceRow::Auxiliary(Auxiliary::Scope { .. }) => {}
            }
        }
        if !selection_sealed(
            result.operations,
            result.authority,
            &format!("{:x}", full.finalize()),
            &result.proof.source_sha256,
        ) || !resources.iter().all(|resource| {
            let parent;
            let generation =
                resource_scope(resource.0, resource.1.cleanup_kind());
            let resource = if let ResourceKey::AgentSkill { agent_id, .. } = &resource.1 {
                parent = (
                    generation,
                    ResourceKey::AgentHome {
                        agent_id: agent_id.clone(),
                    },
                );
                &parent
            } else {
                resource
            };
            disappearance_pair(
                generation,
                absent.get(resource).map(|row| row.0),
                completed.get(resource).map(|row| row.0),
            )
        }) {
            return Err(invalid());
        }
        result.group_digest = format!("{:x}", digest.finalize());
        Ok(result)
    }

    // formal: core — Convert a refused debit into the existing invalid evidence error. | retirement_guard::debit_counters
    pub(super) fn after_accounting(&self) -> Result<[i64; 5]> {
        debit_counters(&self.context.accounting, self.operations, self.authority)
            .ok_or_else(invalid)
    }
}

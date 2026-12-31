//! Validate every source record before folding, retaining only source references.
//! The import artifact remains held even if all mutation histories are valid.
use std::collections::{BTreeMap, BTreeSet};

use super::inventory::{Inventory, Kind};
use super::{Budget, Limits, capacity, capacity_at_least, invalid};
use crate::config::RuntimeConfig;
use crate::failure::Result;
use crate::mutation_authority::{self, Disposition, Record as Authority};
use crate::mutation_journal::{Record as Journal, Status, Subject};
use cma_runtime::admission::JournalStatus;
use cma_runtime::ledger_import_authority::{
    AuthorityObservation, AuthorityPresence, AuthorityRole, authority_new_source, authority_witness,
};
use cma_runtime::ledger_import_budget::Charge;
use cma_runtime::ledger_import_inventory::inventory_lookup;
use cma_runtime::ledger_import_retention::{
    RetainedHistory, charge_retained_index, retain_journal_history, retained_journal_order,
};

type Key = (u64, String);
type Survivors = [Option<usize>; 3];

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Target {
    Worktree { workspace: String, name: String },
    Agent(String),
}

impl Target {
    fn eligible(subject: Subject) -> Option<Self> {
        match subject {
            Subject::AddWorktree {
                workspace, name, ..
            } => Some(Self::Worktree { workspace, name }),
            Subject::InstallAgentSkill { request } => {
                Some(Self::Agent(request.agent_id.as_str().into()))
            }
            Subject::CreateAgentHome { agent_id } => Some(Self::Agent(agent_id)),
            // Historical removal and process outcomes are used as absence
            // and incarnation proofs even after a terminal receipt ages out.
            Subject::RemoveWorktree { .. }
            | Subject::RemoveAgentHome { .. }
            | Subject::OpenAgent { .. }
            | Subject::CloseAgent { .. } => None,
        }
    }
}

#[derive(Default)]
pub(super) struct JournalGroup {
    pub(super) canonical: Option<usize>,
    pub(super) replacement: Option<usize>,
    pub(super) selected: Option<usize>,
    terminal: Option<(Target, Status)>,
    authority_witness: bool,
}

#[derive(Default)]
pub(super) struct Analysis {
    pub(super) authority: BTreeMap<Key, Survivors>,
    pub(super) journals: BTreeMap<Key, JournalGroup>,
    statuses: [u64; 4],
    auxiliary_files: u64,
    metadata: usize,
}

impl Analysis {
    pub(super) fn summary(&self, inventory: &Inventory) -> serde_json::Value {
        let mut summary = inventory.summary();
        summary["semantic_validation"] = "mutation_histories_valid".into();
        summary["authority_resources"] = self.authority.len().into();
        summary["journal_operations"] = self.journals.len().into();
        summary["started"] = self.statuses[0].into();
        summary["completed"] = self.statuses[1].into();
        summary["failed"] = self.statuses[2].into();
        summary["indeterminate"] = self.statuses[3].into();
        summary["auxiliary_files"] = self.auxiliary_files.into();
        summary["auxiliary_recovery"] = "unqualified".into();
        summary
    }

    // formal: core — Retain the exact selected sources in modification order using the proved terminal and witness rules. | ledger_import_retention::retain_journal_history
    pub(super) fn retained_journals(&self, inventory: &Inventory) -> Result<Vec<(u64, usize)>> {
        let mut entries = Vec::with_capacity(self.journals.len());
        for ((scope, operation_id), group) in &self.journals {
            let index = group.selected.ok_or_else(invalid)?;
            let entry = inventory_lookup(&inventory.entries, index).ok_or_else(invalid)?;
            entries.push((
                entry.identity.modification_time(),
                *scope,
                operation_id,
                index,
                group,
            ));
        }
        // The format has no terminal sequence. The source modification time
        // is sealed with the original inventory and survives copying. Resolve
        // equal timestamps by stable scope and operation identity.
        entries.sort_unstable_by_key(|&(time, scope, operation, ..)| {
            retained_journal_order(time, scope, operation)
        });
        let mut targets = BTreeMap::new();
        let mut retained = Vec::with_capacity(entries.len());
        for (_, scope, _, index, group) in entries.into_iter().rev() {
            if let Some((target, status)) = &group.terminal {
                let history = targets.entry((scope, target)).or_insert(RetainedHistory {
                    count: 0,
                    has_failure: false,
                });
                let status = match status {
                    Status::Started => JournalStatus::Started,
                    Status::Completed => JournalStatus::Completed,
                    Status::Failed => JournalStatus::Failed,
                    Status::Indeterminate => JournalStatus::Indeterminate,
                };
                // Retirement refuses the group if any historical outcome failed.
                let Some(next) = retain_journal_history(status, group.authority_witness, *history)
                else {
                    continue;
                };
                *history = next;
            }
            retained.push((scope, index));
        }
        retained.reverse();
        Ok(retained)
    }

    // formal: core — Carry the exact charged byte total forward and report it when it exceeds the index budget. | ledger_import_retention::charge_retained_index
    fn reserve(&mut self, key: &str) -> Result<()> {
        match charge_retained_index(self.metadata, key.as_bytes()) {
            Charge::Within(total) => {
                self.metadata = total;
                Ok(())
            }
            Charge::Exceeds(total) => {
                self.metadata = total;
                Err(capacity_at_least("index_metadata_bytes", total as u128))
            }
            Charge::Overflow => Err(capacity()),
        }
    }
}

pub(super) fn analyze(config: &RuntimeConfig, inventory: &Inventory) -> Result<Analysis> {
    analyze_budget(config, inventory, Budget::new(Limits::default()))
}

pub(super) fn analyze_budget(
    config: &RuntimeConfig,
    inventory: &Inventory,
    mut budget: Budget,
) -> Result<Analysis> {
    analyze_with_budget(config, inventory, &mut budget)
}

pub(super) fn analyze_with_budget(
    config: &RuntimeConfig,
    inventory: &Inventory,
    budget: &mut Budget,
) -> Result<Analysis> {
    budget.check()?;
    let mut result = Analysis::default();
    let mut binding = false;
    for (index, entry) in inventory.entries.iter().enumerate() {
        budget.check()?;
        let root = inventory.roots.get(entry.directory).ok_or_else(invalid)?;
        let bytes = inventory.read(index, budget)?;
        let path = root.path.join(&entry.name);
        let mut scoped = config.clone();
        if root.scope != 0 {
            scoped.generation = root.scope;
        }
        match root.kind {
            Kind::Authority if entry.temporary => {} // V1 ignores unpublished authority.
            Kind::Authority => {
                super::json::check(&bytes)?;
                let record =
                    Authority::decode_inventory(&bytes, &scoped, &path).map_err(|_| invalid())?;
                result.authority(index, record, &scoped, inventory, budget)?;
            }
            Kind::Journal => {
                super::json::check(&bytes)?;
                let record = Journal::decode(&bytes, &scoped).map_err(|_| invalid())?;
                if record.inventory_name(&scoped).parent() != path.parent()
                    || (!entry.temporary && record.inventory_name(&scoped) != path)
                {
                    return Err(invalid());
                }
                result.journal(index, record, &scoped, inventory, budget)?;
            }
            Kind::Workspace => {
                super::json::check(&bytes)?;
                crate::workspace_journal::validate_inventory(
                    &bytes,
                    config,
                    &path,
                    entry.temporary,
                )
                .map_err(|_| invalid())?;
                result.auxiliary_files += 1;
            }
            Kind::Installation => {
                super::json::check(&bytes)?;
                let record = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
                crate::install_state_validation::validate_record(config, &record)
                    .map_err(|_| invalid())?;
                result.auxiliary_files += 1;
            }
            Kind::Ownership => {
                if entry.name == "binding.json" {
                    super::json::check(&bytes)?;
                    crate::persistent_home::Binding::validate_inventory(&bytes, config)
                        .map_err(|_| invalid())?;
                    if binding {
                        return Err(invalid());
                    }
                    binding = true;
                }
                result.auxiliary_files += 1;
            }
        }
    }
    if !binding {
        return Err(invalid());
    }
    for ((scope, _), group) in &mut result.journals {
        let mut scoped = config.clone();
        if *scope != 0 {
            scoped.generation = *scope;
        }
        let canonical = group.canonical.ok_or_else(invalid)?;
        let record = journal(inventory, canonical, &scoped, budget)?;
        let mut selected = canonical;
        let mut status = record.status();
        if let Some(index) = group.replacement {
            let candidate = journal(inventory, index, &scoped, budget)?;
            record
                .inventory_replacement(&candidate)
                .map_err(|_| invalid())?;
            if record.status() == Status::Started {
                selected = index;
                status = candidate.status();
            } else if record != candidate {
                return Err(invalid());
            }
        }
        group.selected = Some(selected);
        if matches!(status, Status::Completed | Status::Failed) {
            group.terminal =
                Target::eligible(record.operation().subject).map(|target| (target, status));
        }
        result.statuses[match status {
            Status::Started => 0,
            Status::Completed => 1,
            Status::Failed => 2,
            Status::Indeterminate => 3,
        }] += 1;
    }
    for ((scope, _), survivors) in &result.authority {
        let mut scoped = config.clone();
        if *scope != 0 {
            scoped.generation = *scope;
        }
        // A single absent record can be both the first and latest witness.
        for index in survivors.iter().flatten().copied().collect::<BTreeSet<_>>() {
            let entry = &inventory.entries[index];
            let root = &inventory.roots[entry.directory];
            let record = Authority::decode_inventory(
                &inventory.read(index, budget)?,
                &scoped,
                &root.path.join(&entry.name),
            )
            .map_err(|_| invalid())?;
            let key = (*scope, record.operation().operation_id);
            if let Some(group) = result.journals.get_mut(&key) {
                group.authority_witness = true;
            }
        }
    }
    budget.check()?;
    Ok(result)
}

impl Analysis {
    // formal: core — Validate every observed history before retaining its exact present and absent source witnesses. | ledger_import_authority::authority_witness
    fn authority(
        &mut self,
        index: usize,
        record: Authority,
        config: &RuntimeConfig,
        inventory: &Inventory,
        budget: &mut Budget,
    ) -> Result<()> {
        let scope = inventory.roots[inventory.entries[index].directory].scope;
        let resource = serde_json::to_string(&record.resource).map_err(|_| invalid())?;
        let key = (scope, resource);
        if !self.authority.contains_key(&key) {
            self.reserve(&key.1)?;
        }
        let survivors = self.authority.entry(key).or_insert([None; 3]);
        let mut records = Vec::with_capacity(4);
        for prior in survivors.iter().flatten() {
            if !authority_new_source(&records, *prior) {
                continue;
            }
            let entry = &inventory.entries[*prior];
            let root = &inventory.roots[entry.directory];
            let bytes = inventory.read(*prior, budget)?;
            records.push((
                *prior,
                Authority::decode_inventory(&bytes, config, &root.path.join(&entry.name))
                    .map_err(|_| invalid())?,
            ));
        }
        records.push((index, record));
        mutation_authority::validate_history(
            &records.iter().map(|(_, record)| record).collect::<Vec<_>>(),
        )
        .map_err(|_| invalid())?;
        let observations = records
            .iter()
            .map(|(source, record)| AuthorityObservation {
                source: *source,
                fence: record.authority_fence,
                presence: match record.disposition {
                    Disposition::Present => AuthorityPresence::Present,
                    Disposition::Absent => AuthorityPresence::Absent,
                },
            })
            .collect::<Vec<_>>();
        *survivors = [
            authority_witness(&observations, AuthorityRole::LatestPresent),
            authority_witness(&observations, AuthorityRole::FirstAbsent),
            authority_witness(&observations, AuthorityRole::LatestAbsent),
        ];
        Ok(())
    }

    fn journal(
        &mut self,
        index: usize,
        record: Journal,
        config: &RuntimeConfig,
        inventory: &Inventory,
        budget: &mut Budget,
    ) -> Result<()> {
        let entry = &inventory.entries[index];
        let scope = inventory.roots[entry.directory].scope;
        let key = (scope, record.operation().operation_id);
        if !self.journals.contains_key(&key) {
            self.reserve(&key.1)?;
        }
        let group = self.journals.entry(key).or_default();
        if entry.temporary {
            if record.status() == Status::Started {
                return Err(invalid());
            }
            if let Some(prior) = group.replacement {
                if journal(inventory, prior, config, budget)? != record {
                    return Err(invalid());
                }
            }
            // Sorted input chooses the same final replacement as V1 reconcile.
            group.replacement = Some(index);
        } else if group.canonical.replace(index).is_some() {
            return Err(invalid());
        }
        Ok(())
    }
}

fn journal(
    inventory: &Inventory,
    index: usize,
    config: &RuntimeConfig,
    budget: &mut Budget,
) -> Result<Journal> {
    Journal::decode(&inventory.read(index, budget)?, config).map_err(|_| invalid())
}

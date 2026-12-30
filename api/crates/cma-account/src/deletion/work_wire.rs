//! Serde representation of the account receipt's work fields.

use super::{AccountDeletionStatus, ErasureInventory, ErasureLease, ErasureStep, ErasureWork};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;

#[derive(Serialize, Deserialize)]
#[serde(rename = "ErasureLease", deny_unknown_fields)]
struct ErasureLeaseWire<Text> {
    holder: Text,
    fence: u64,
    token: Text,
    expires_at: Text,
}

impl Serialize for ErasureLease {
    // formal: blocked — The Serde Serializer applies the original named wire fields and tags. | lease_and_audit_keep_the_existing_serde_layout
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        ErasureLeaseWire {
            holder: self.holder.as_str(),
            fence: self.fence,
            token: self.token.as_str(),
            expires_at: self.expires_at.as_str(),
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ErasureLease {
    // formal: blocked — The Serde Deserializer restores the original wire fields and tags. | lease_and_audit_keep_the_existing_serde_layout
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = ErasureLeaseWire::<String>::deserialize(deserializer)?;
        Ok(Self {
            holder: wire.holder,
            fence: wire.fence,
            token: wire.token,
            expires_at: wire.expires_at,
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(
    rename = "ErasureWork",
    deny_unknown_fields,
    bound(deserialize = "Text: Deserialize<'de>, Lease: Deserialize<'de>")
)]
struct ErasureWorkWire<Text, Lease> {
    ready_at: Text,
    attempts: u32,
    next_fence: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lease: Option<Lease>,
}

impl Serialize for ErasureWork {
    // formal: blocked — The Serde Serializer applies the original named wire fields and tags. | lease_and_audit_keep_the_existing_serde_layout
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        ErasureWorkWire {
            ready_at: self.ready_at.as_str(),
            attempts: self.attempts,
            next_fence: self.next_fence,
            lease: self.lease.as_ref(),
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ErasureWork {
    // formal: blocked — The Serde Deserializer restores the original wire fields and tags. | lease_and_audit_keep_the_existing_serde_layout
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = ErasureWorkWire::<String, ErasureLease>::deserialize(deserializer)?;
        Ok(Self {
            ready_at: wire.ready_at,
            attempts: wire.attempts,
            next_fence: wire.next_fence,
            lease: wire.lease,
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename = "ErasureInventory", deny_unknown_fields)]
struct ErasureInventoryWire<Ids, Counts> {
    sandboxes: Ids,
    workspaces: Ids,
    worktrees: Ids,
    agents: Ids,
    launches: Ids,
    bindings: Ids,
    triggers: Ids,
    bots: Ids,
    documents: Ids,
    homes: Ids,
    pending_key_ids: Ids,
    counts: Counts,
}
impl Serialize for ErasureInventory {
    // formal: blocked — Serde Serializer writes the original inventory fields and counts. | completion_scrubs_each_personal_inventory_without_losing_aggregate_counts
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        ErasureInventoryWire {
            sandboxes: &self.sandboxes,
            workspaces: &self.workspaces,
            worktrees: &self.worktrees,
            agents: &self.agents,
            launches: &self.launches,
            bindings: &self.bindings,
            triggers: &self.triggers,
            bots: &self.bots,
            documents: &self.documents,
            homes: &self.homes,
            pending_key_ids: &self.pending_key_ids,
            counts: &self.counts,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ErasureInventory {
    // formal: blocked — Serde Deserializer enforces the inventory field types and unknown-field rule. | completion_scrubs_each_personal_inventory_without_losing_aggregate_counts
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire =
            ErasureInventoryWire::<Vec<String>, BTreeMap<String, u64>>::deserialize(deserializer)?;
        Ok(Self {
            sandboxes: wire.sandboxes,
            workspaces: wire.workspaces,
            worktrees: wire.worktrees,
            agents: wire.agents,
            launches: wire.launches,
            bindings: wire.bindings,
            triggers: wire.triggers,
            bots: wire.bots,
            documents: wire.documents,
            homes: wire.homes,
            pending_key_ids: wire.pending_key_ids,
            counts: wire.counts,
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename = "AccountDeletionStatus", rename_all = "snake_case")]
enum AccountDeletionStatusWire {
    Running,
    Blocked,
    Completed,
}

impl Serialize for AccountDeletionStatus {
    // formal: blocked — Serde Serializer writes the original status tags. | lease_writes_keep_the_exact_work_fields
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let wire = match self {
            Self::Running => AccountDeletionStatusWire::Running,
            Self::Blocked => AccountDeletionStatusWire::Blocked,
            Self::Completed => AccountDeletionStatusWire::Completed,
        };
        wire.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for AccountDeletionStatus {
    // formal: blocked — Serde Deserializer reads the original status tags. | lease_writes_keep_the_exact_work_fields
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(
            match AccountDeletionStatusWire::deserialize(deserializer)? {
                AccountDeletionStatusWire::Running => Self::Running,
                AccountDeletionStatusWire::Blocked => Self::Blocked,
                AccountDeletionStatusWire::Completed => Self::Completed,
            },
        )
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename = "ErasureStep", rename_all = "snake_case")]
enum ErasureStepWire {
    Inventory,
    RetireSandboxes,
    ReleaseHomes,
    EraseRecords,
    EraseObjects,
    RevokeCredentials,
    VerifyNoResidue,
}

impl Serialize for ErasureStep {
    // formal: blocked — Serde Serializer writes the original persisted erasure step tags. | only_the_immediate_successor_can_advance
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let wire = match self {
            Self::Inventory => ErasureStepWire::Inventory,
            Self::RetireSandboxes => ErasureStepWire::RetireSandboxes,
            Self::ReleaseHomes => ErasureStepWire::ReleaseHomes,
            Self::EraseRecords => ErasureStepWire::EraseRecords,
            Self::EraseObjects => ErasureStepWire::EraseObjects,
            Self::RevokeCredentials => ErasureStepWire::RevokeCredentials,
            Self::VerifyNoResidue => ErasureStepWire::VerifyNoResidue,
        };
        wire.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ErasureStep {
    // formal: blocked — Serde Deserializer recognizes the original persisted erasure step tags. | only_the_immediate_successor_can_advance
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match ErasureStepWire::deserialize(deserializer)? {
            ErasureStepWire::Inventory => Self::Inventory,
            ErasureStepWire::RetireSandboxes => Self::RetireSandboxes,
            ErasureStepWire::ReleaseHomes => Self::ReleaseHomes,
            ErasureStepWire::EraseRecords => Self::EraseRecords,
            ErasureStepWire::EraseObjects => Self::EraseObjects,
            ErasureStepWire::RevokeCredentials => Self::RevokeCredentials,
            ErasureStepWire::VerifyNoResidue => Self::VerifyNoResidue,
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename = "StepProgress", deny_unknown_fields)]
struct StepProgressWire<Text, Counts> {
    step: ErasureStep,
    completed_at: Text,
    counts: Counts,
}

impl Serialize for super::StepProgress {
    // formal: blocked — Serde writes the step, timestamp and counts selected by work_policy::advance_erasure_work. | erasure_transitions_write_exact_audits_and_refuse_atomically
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        StepProgressWire {
            step: self.step,
            completed_at: self.completed_at.as_str(),
            counts: &self.counts,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for super::StepProgress {
    // formal: blocked — Serde decodes the stored progress fields with their original names and types. | erasure_transitions_write_exact_audits_and_refuse_atomically
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = StepProgressWire::deserialize(deserializer)?;
        Ok(Self {
            step: wire.step,
            completed_at: wire.completed_at,
            counts: wire.counts,
        })
    }
}

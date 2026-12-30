//! Preserve the stored usage event shape at the Serde boundary.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use cma_types::{SandboxId, SubjectId};

use crate::sandbox_usage::{Allocation, UsageEvent, UsageEventKind, UsageTotals};

#[derive(Serialize, Deserialize)]
#[serde(remote = "SandboxId", transparent)]
struct SandboxIdWire(String);

#[derive(Serialize, Deserialize)]
#[serde(remote = "SubjectId", transparent)]
struct SubjectIdWire(String);

#[derive(Serialize, Deserialize)]
#[serde(remote = "UsageEvent", rename = "UsageEvent", deny_unknown_fields)]
struct UsageEventWire {
    #[serde(with = "SandboxIdWire")]
    sandbox_id: SandboxId,
    #[serde(with = "SubjectIdWire")]
    owner: SubjectId,
    revision: u64,
    source_seq: u64,
    kind: UsageEventKind,
    started_at: u64,
    ended_at: u64,
    allocation: Allocation,
    next_allocation: Allocation,
    status: String,
    quantity: UsageTotals,
}

impl Serialize for UsageEvent {
    // formal: no decision — Serialize the existing usage event fields through the wire definition.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        UsageEventWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for UsageEvent {
    // formal: no decision — Decode the stored fields using Serde's wire definition.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        UsageEventWire::deserialize(deserializer)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Allocation", rename = "Allocation", deny_unknown_fields)]
struct AllocationWire {
    running: bool,
    cpu_millis: u32,
    memory_mib: u32,
    disk_gib: u32,
}

impl Serialize for Allocation {
    // formal: no decision — Encode the stored representation through the wire definition.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        AllocationWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for Allocation {
    // formal: no decision — Decode the stored representation through the wire definition.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        AllocationWire::deserialize(deserializer)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "UsageTotals", rename = "UsageTotals", deny_unknown_fields)]
struct UsageTotalsWire {
    uptime_seconds: u64,
    cpu_millis_seconds: u64,
    memory_mib_seconds: u64,
    disk_gib_seconds: u64,
}

impl Serialize for UsageTotals {
    // formal: no decision — Encode the stored representation through the wire definition.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        UsageTotalsWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for UsageTotals {
    // formal: no decision — Decode the stored representation through the wire definition.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        UsageTotalsWire::deserialize(deserializer)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(
    remote = "UsageEventKind",
    rename = "UsageEventKind",
    rename_all = "snake_case"
)]
enum UsageEventKindWire {
    Created,
    Started,
    Paused,
    Resumed,
    Terminated,
    ResourcesChanged,
    StateChanged,
    Checkpoint,
    Baseline,
}

impl Serialize for UsageEventKind {
    // formal: no decision — Encode the stored representation through the wire definition.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        UsageEventKindWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for UsageEventKind {
    // formal: no decision — Decode the stored representation through the wire definition.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        UsageEventKindWire::deserialize(deserializer)
    }
}

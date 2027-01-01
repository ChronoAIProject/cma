#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("catalog_projection_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const SCHEDULES_COLLECTION: &str = "home_backup_schedules";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const BACKUPS_COLLECTION: &str = "home_backups";

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CatalogCollection {
    Sandbox,
    Schedule,
    Backup,
}

/// Rule — Dispatch the three exact catalog collection names and refuse every other name.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_projection_collection_rule(name, result)))]
pub fn catalog_projection_collection(name: &str) -> Result<CatalogCollection, &'static str> {
    if name == "sandboxes" {
        Ok(CatalogCollection::Sandbox)
    } else if name == SCHEDULES_COLLECTION {
        Ok(CatalogCollection::Schedule)
    } else if name == BACKUPS_COLLECTION {
        Ok(CatalogCollection::Backup)
    } else {
        Err("catalog_export_invalid_scope")
    }
}

/// Rule — Allow only integers in the safe signed JSON range.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_int64_rule(value, result)))]
pub fn catalog_int64(value: i64) -> Result<(), &'static str> {
    const MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;
    if value < -MAX_SAFE_INTEGER || value > MAX_SAFE_INTEGER {
        Err("catalog_export_numeric_range")
    } else {
        Ok(())
    }
}

/// Rule — Treat an absent decoded record as the fixed invalid-record refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_decoded_rule(observed, result)))]
pub fn catalog_decoded<T>(observed: Option<T>) -> Result<T, &'static str> {
    match observed {
        Some(value) => Ok(value),
        None => Err("catalog_export_invalid_record"),
    }
}

/// Rule — The Sandbox view contains its identifier, the owner's digest and the retained home.
#[cfg_attr(verus_keep_ghost, verus_spec(fields => ensures catalog_sandbox_fields_rule(id, owner_digest, home, fields)))]
pub fn catalog_sandbox_fields<T>(id: T, owner_digest: T, home: T) -> [(&'static str, T); 3] {
    [("id", id), ("owner_sha256", owner_digest), ("home", home)]
}

/// Rule — Export the released flag and the receipt observation as distinct fields.
#[cfg_attr(verus_keep_ghost, verus_spec(fields => ensures catalog_home_fields_rule(released, receipt, fields)))]
pub fn catalog_home_fields<T>(released: T, receipt: T) -> [(&'static str, T); 2] {
    [("released", released), ("receipt", receipt)]
}

/// Rule — Export only the three original home receipt fields with their own values.
#[cfg_attr(verus_keep_ghost, verus_spec(fields => ensures catalog_receipt_fields_rule(generation, identity, reference, fields)))]
pub fn catalog_receipt_fields<T>(
    generation: T,
    identity: T,
    reference: T,
) -> [(&'static str, T); 3] {
    [
        ("storage_generation", generation),
        ("home_identity", identity),
        ("storage_reference", reference),
    ]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CatalogAuthority {
    pub validation: &'static str,
    pub lease_present: bool,
}

/// Rule — Disclose only the fixed codec version and whether the actual lease exists.
#[cfg_attr(verus_keep_ghost, verus_spec(view => ensures catalog_authority_rule(lease_present, view)))]
pub fn catalog_authority(lease_present: bool) -> CatalogAuthority {
    CatalogAuthority {
        validation: "strict_codec_v1",
        lease_present,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CatalogScheduleFields<T> {
    pub id: T,
    pub home: T,
    pub state: T,
    pub next_due_at: T,
    pub last_ready_at: T,
    pub last_ready_backup_id: T,
    pub in_flight: T,
    pub revision: T,
    pub next_fence: T,
    pub authority: T,
}

/// Rule — Export the exact schedule fields with a separate redacted authority view.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_schedule_fields_rule(fields, result)))]
pub fn catalog_schedule_fields<T>(fields: CatalogScheduleFields<T>) -> [(&'static str, T); 10] {
    [
        ("id", fields.id),
        ("home", fields.home),
        ("state", fields.state),
        ("next_due_at", fields.next_due_at),
        ("last_ready_at", fields.last_ready_at),
        ("last_ready_backup_id", fields.last_ready_backup_id),
        ("in_flight", fields.in_flight),
        ("revision", fields.revision),
        ("next_fence", fields.next_fence),
        ("authority", fields.authority),
    ]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CatalogBackupFields<T> {
    pub id: T,
    pub sandbox_id: T,
    pub epoch: T,
    pub source: T,
    pub cut: T,
    pub storage: T,
    pub custody: T,
    pub retention: T,
    pub state: T,
    pub restore_pins: T,
    pub next_fence: T,
    pub revision: T,
    pub failure: T,
    pub erasure: T,
    pub authority: T,
}

/// Rule — Export the exact backup fields with a separate redacted authority view.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_backup_fields_rule(fields, result)))]
pub fn catalog_backup_fields<T>(fields: CatalogBackupFields<T>) -> [(&'static str, T); 15] {
    [
        ("id", fields.id),
        ("sandbox_id", fields.sandbox_id),
        ("epoch", fields.epoch),
        ("source", fields.source),
        ("cut", fields.cut),
        ("storage", fields.storage),
        ("custody", fields.custody),
        ("retention", fields.retention),
        ("state", fields.state),
        ("restore_pins", fields.restore_pins),
        ("next_fence", fields.next_fence),
        ("revision", fields.revision),
        ("failure", fields.failure),
        ("erasure", fields.erasure),
        ("authority", fields.authority),
    ]
}

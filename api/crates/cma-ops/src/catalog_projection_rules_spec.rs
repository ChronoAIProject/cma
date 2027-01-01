verus! {

pub open spec fn catalog_projection_collection_rule(name: &str, result: Result<CatalogCollection, &str>) -> bool {
    match result {
        Ok(CatalogCollection::Sandbox) => name@ == "sandboxes"@,
        Ok(CatalogCollection::Schedule) => name@ == "home_backup_schedules"@,
        Ok(CatalogCollection::Backup) => name@ == "home_backups"@,
        Err(error) => error@ == "catalog_export_invalid_scope"@
            && name@ != "sandboxes"@ && name@ != "home_backup_schedules"@ && name@ != "home_backups"@,
    }
}

pub open spec fn catalog_int64_rule(value: i64, result: Result<(), &str>) -> bool {
    match result {
        Ok(()) => -9_007_199_254_740_991 <= value <= 9_007_199_254_740_991,
        Err(error) => error@ == "catalog_export_numeric_range"@
            && (value < -9_007_199_254_740_991 || value > 9_007_199_254_740_991),
    }
}

pub open spec fn catalog_decoded_rule<T>(observed: Option<T>, result: Result<T, &str>) -> bool {
    match result {
        Ok(value) => observed == Some(value),
        Err(error) => observed is None && error@ == "catalog_export_invalid_record"@,
    }
}

pub open spec fn catalog_sandbox_fields_rule<T>(id: T, owner_digest: T, home: T, result: [(&str, T); 3]) -> bool {
    &&& result[0].0@ == "id"@ && result[0].1 == id
    &&& result[1].0@ == "owner_sha256"@ && result[1].1 == owner_digest
    &&& result[2].0@ == "home"@ && result[2].1 == home
}

pub open spec fn catalog_home_fields_rule<T>(released: T, receipt: T, result: [(&str, T); 2]) -> bool {
    &&& result[0].0@ == "released"@ && result[0].1 == released
    &&& result[1].0@ == "receipt"@ && result[1].1 == receipt
}

pub open spec fn catalog_receipt_fields_rule<T>(generation: T, identity: T, reference: T, result: [(&str, T); 3]) -> bool {
    &&& result[0].0@ == "storage_generation"@ && result[0].1 == generation
    &&& result[1].0@ == "home_identity"@ && result[1].1 == identity
    &&& result[2].0@ == "storage_reference"@ && result[2].1 == reference
}

pub open spec fn catalog_authority_rule(lease_present: bool, view: CatalogAuthority) -> bool {
    &&& view.validation@ == "strict_codec_v1"@
    &&& view.lease_present == lease_present
}

pub open spec fn catalog_schedule_fields_rule<T>(fields: CatalogScheduleFields<T>, result: [(&str, T); 10]) -> bool {
    &&& result[0].0@ == "id"@ && result[0].1 == fields.id
    &&& result[1].0@ == "home"@ && result[1].1 == fields.home
    &&& result[2].0@ == "state"@ && result[2].1 == fields.state
    &&& result[3].0@ == "next_due_at"@ && result[3].1 == fields.next_due_at
    &&& result[4].0@ == "last_ready_at"@ && result[4].1 == fields.last_ready_at
    &&& result[5].0@ == "last_ready_backup_id"@ && result[5].1 == fields.last_ready_backup_id
    &&& result[6].0@ == "in_flight"@ && result[6].1 == fields.in_flight
    &&& result[7].0@ == "revision"@ && result[7].1 == fields.revision
    &&& result[8].0@ == "next_fence"@ && result[8].1 == fields.next_fence
    &&& result[9].0@ == "authority"@ && result[9].1 == fields.authority
}

pub open spec fn catalog_backup_fields_rule<T>(fields: CatalogBackupFields<T>, result: [(&str, T); 15]) -> bool {
    &&& result[0].0@ == "id"@ && result[0].1 == fields.id
    &&& result[1].0@ == "sandbox_id"@ && result[1].1 == fields.sandbox_id
    &&& result[2].0@ == "epoch"@ && result[2].1 == fields.epoch
    &&& result[3].0@ == "source"@ && result[3].1 == fields.source
    &&& result[4].0@ == "cut"@ && result[4].1 == fields.cut
    &&& result[5].0@ == "storage"@ && result[5].1 == fields.storage
    &&& result[6].0@ == "custody"@ && result[6].1 == fields.custody
    &&& result[7].0@ == "retention"@ && result[7].1 == fields.retention
    &&& result[8].0@ == "state"@ && result[8].1 == fields.state
    &&& result[9].0@ == "restore_pins"@ && result[9].1 == fields.restore_pins
    &&& result[10].0@ == "next_fence"@ && result[10].1 == fields.next_fence
    &&& result[11].0@ == "revision"@ && result[11].1 == fields.revision
    &&& result[12].0@ == "failure"@ && result[12].1 == fields.failure
    &&& result[13].0@ == "erasure"@ && result[13].1 == fields.erasure
    &&& result[14].0@ == "authority"@ && result[14].1 == fields.authority
}

}

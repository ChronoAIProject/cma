use cma_ops::catalog_projection_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_catalog_projection_collection() {
    proof! { reveal_strlit("home_backups"); reveal_strlit("home_backup_schedules"); reveal_strlit("sandboxes"); reveal_strlit("other"); }
    let backup = catalog_projection_collection("home_backups");
    assert(backup matches Ok(kind) && kind is Backup); // checks catalog_projection_collection_rule as catalog-projection-collection with catalog_projection_client::check_catalog_projection_collection in catalog_projection_boundary::catalog_refuses_unsafe_nested_values_before_dispatch
    let schedule = catalog_projection_collection("home_backup_schedules");
    assert(schedule matches Ok(kind) && kind is Schedule);
    let sandbox = catalog_projection_collection("sandboxes");
    assert(sandbox matches Ok(kind) && kind is Sandbox);
    let other = catalog_projection_collection("other");
    assert(other matches Err(error) && error@ == "catalog_export_invalid_scope"@);
}

pub fn check_catalog_int64(value: i64) {
    let upper = catalog_int64(9_007_199_254_740_992);
    assert(upper matches Err(error) && error@ == "catalog_export_numeric_range"@); // checks catalog_int64_rule as catalog-int64 with catalog_projection_client::check_catalog_int64 in catalog_projection_boundary::catalog_refuses_unsafe_nested_values_before_dispatch
    let lower = catalog_int64(-9_007_199_254_740_992);
    assert(lower is Err);
    let upper_ok = catalog_int64(9_007_199_254_740_991);
    let lower_ok = catalog_int64(-9_007_199_254_740_991);
    assert(upper_ok is Ok && lower_ok is Ok);
    let arbitrary = catalog_int64(value);
    assert(arbitrary is Ok <==> -9_007_199_254_740_991 <= value <= 9_007_199_254_740_991);
}

pub fn check_catalog_decoded(value: u8) {
    let observed = catalog_decoded(Some(value));
    assert(observed == Ok(value)); // checks catalog_decoded_rule as catalog-decoded with catalog_projection_client::check_catalog_decoded in catalog_projection_boundary::catalog_refuses_unsafe_nested_values_before_dispatch
    let missing = catalog_decoded(None::<u8>);
    assert(missing matches Err(error) && error@ == "catalog_export_invalid_record"@);
}

pub fn check_catalog_sandbox_fields() {
    let fields = catalog_sandbox_fields(2u8, 3u8, 5u8);
    assert(fields[0].0@ == "id"@ && fields[0].1 == 2); // checks catalog_sandbox_fields_rule as catalog-sandbox-fields with catalog_projection_client::check_catalog_sandbox_fields in catalog_projection_boundary::catalog_sandbox_keeps_only_the_digest_and_original_home
    assert(fields[1].0@ == "owner_sha256"@ && fields[1].1 == 3);
    assert(fields[2].0@ == "home"@ && fields[2].1 == 5);
}

pub fn check_catalog_home_fields() {
    let fields = catalog_home_fields(2u8, 3u8);
    assert(fields[0].0@ == "released"@ && fields[0].1 == 2); // checks catalog_home_fields_rule as catalog-home-fields with catalog_projection_client::check_catalog_home_fields in catalog_projection_boundary::catalog_sandbox_keeps_only_the_digest_and_original_home
    assert(fields[1].0@ == "receipt"@ && fields[1].1 == 3);
}

pub fn check_catalog_receipt_fields() {
    let fields = catalog_receipt_fields(2u8, 3u8, 5u8);
    assert(fields[0].0@ == "storage_generation"@ && fields[0].1 == 2); // checks catalog_receipt_fields_rule as catalog-receipt-fields with catalog_projection_client::check_catalog_receipt_fields in catalog_projection_boundary::catalog_sandbox_keeps_only_the_digest_and_original_home
    assert(fields[1].0@ == "home_identity"@ && fields[1].1 == 3);
    assert(fields[2].0@ == "storage_reference"@ && fields[2].1 == 5);
}

pub fn check_catalog_authority(present: bool) {
    let held = catalog_authority(true);
    assert(held.lease_present); // checks catalog_authority_rule as catalog-authority with catalog_projection_client::check_catalog_authority in catalog_projection_boundary::catalog_backup_keeps_the_exact_json_fields
    assert(held.validation@ == "strict_codec_v1"@);
    let bare = catalog_authority(false);
    assert(!bare.lease_present);
    let current = catalog_authority(present);
    assert(current.lease_present == present);
}

pub fn check_catalog_schedule_fields() {
    let fields = catalog_schedule_fields(CatalogScheduleFields {
        id: 0u8,
        home: 1u8,
        state: 2u8,
        next_due_at: 3u8,
        last_ready_at: 4u8,
        last_ready_backup_id: 5u8,
        in_flight: 6u8,
        revision: 7u8,
        next_fence: 8u8,
        authority: 9u8,
    });
    assert(fields[0].0@ == "id"@ && fields[0].1 == 0); // checks catalog_schedule_fields_rule as catalog-schedule-fields with catalog_projection_client::check_catalog_schedule_fields in catalog_projection_boundary::catalog_schedule_keeps_the_exact_json_fields
    assert(fields[1].0@ == "home"@ && fields[1].1 == 1);
    assert(fields[2].0@ == "state"@ && fields[2].1 == 2);
    assert(fields[3].0@ == "next_due_at"@ && fields[3].1 == 3);
    assert(fields[4].0@ == "last_ready_at"@ && fields[4].1 == 4);
    assert(fields[5].0@ == "last_ready_backup_id"@ && fields[5].1 == 5);
    assert(fields[6].0@ == "in_flight"@ && fields[6].1 == 6);
    assert(fields[7].0@ == "revision"@ && fields[7].1 == 7);
    assert(fields[8].0@ == "next_fence"@ && fields[8].1 == 8);
    assert(fields[9].0@ == "authority"@ && fields[9].1 == 9);
}

pub fn check_catalog_backup_fields() {
    let fields = catalog_backup_fields(CatalogBackupFields {
        id: 0u8,
        sandbox_id: 1u8,
        epoch: 2u8,
        source: 3u8,
        cut: 4u8,
        storage: 5u8,
        custody: 6u8,
        retention: 7u8,
        state: 8u8,
        restore_pins: 9u8,
        next_fence: 10u8,
        revision: 11u8,
        failure: 12u8,
        erasure: 13u8,
        authority: 14u8,
    });
    assert(fields[0].0@ == "id"@ && fields[0].1 == 0); // checks catalog_backup_fields_rule as catalog-backup-fields with catalog_projection_client::check_catalog_backup_fields in catalog_projection_boundary::catalog_backup_keeps_the_exact_json_fields
    assert(fields[1].0@ == "sandbox_id"@ && fields[1].1 == 1);
    assert(fields[2].0@ == "epoch"@ && fields[2].1 == 2);
    assert(fields[3].0@ == "source"@ && fields[3].1 == 3);
    assert(fields[4].0@ == "cut"@ && fields[4].1 == 4);
    assert(fields[5].0@ == "storage"@ && fields[5].1 == 5);
    assert(fields[6].0@ == "custody"@ && fields[6].1 == 6);
    assert(fields[7].0@ == "retention"@ && fields[7].1 == 7);
    assert(fields[8].0@ == "state"@ && fields[8].1 == 8);
    assert(fields[9].0@ == "restore_pins"@ && fields[9].1 == 9);
    assert(fields[10].0@ == "next_fence"@ && fields[10].1 == 10);
    assert(fields[11].0@ == "revision"@ && fields[11].1 == 11);
    assert(fields[12].0@ == "failure"@ && fields[12].1 == 12);
    assert(fields[13].0@ == "erasure"@ && fields[13].1 == 13);
    assert(fields[14].0@ == "authority"@ && fields[14].1 == 14);
}

} // verus!

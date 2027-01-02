use cma_ops::catalog_snapshot_wire_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_snapshot_identity() {
    let result = catalog_snapshot_identity(1u8, 2u8);
    assert(result[0].0@ == "source_revision_claim"@ && (result[0].1 matches CatalogJsonField::Observed(value) && value == 1)); // checks catalog_snapshot_identity_rule with catalog_snapshot_wire_client::check_snapshot_identity in catalog_snapshot_boundary::catalog_snapshot_keeps_original_wire_fields
    assert(result[1].0@ == "executable_sha256"@ && (result[1].1 matches CatalogJsonField::Observed(value) && value == 2));
}

pub fn check_snapshot_stamp() {
    let result = catalog_snapshot_stamp(1u8, 2u8, 3u8, 4u8);
    assert(result[0].0@ == "time"@ && (result[0].1 matches CatalogJsonField::Observed(value) && value == 1)); // checks catalog_snapshot_stamp_rule with catalog_snapshot_wire_client::check_snapshot_stamp in catalog_snapshot_boundary::catalog_snapshot_keeps_original_wire_fields
    assert(result[1].0@ == "increment"@ && (result[1].1 matches CatalogJsonField::Observed(value) && value == 2));
    assert(result[2].0@ == "session_sha256"@ && (result[2].1 matches CatalogJsonField::Observed(value) && value == 3));
    assert(result[3].0@ == "scope_sha256"@ && (result[3].1 matches CatalogJsonField::Observed(value) && value == 4));
}

pub fn check_snapshot_collection_fields() {
    let result = catalog_snapshot_collection_fields(1u8, 2u8, 3u8, 4u8);
    assert(result[0].0@ == "rows"@ && (result[0].1 matches CatalogJsonField::Observed(value) && value == 1)); // checks catalog_snapshot_collection_fields_rule with catalog_snapshot_wire_client::check_snapshot_collection_fields in catalog_snapshot_boundary::catalog_snapshot_keeps_original_wire_fields
    assert(result[1].0@ == "count"@ && (result[1].1 matches CatalogJsonField::Observed(value) && value == 2));
    assert(result[2].0@ == "pages"@ && (result[2].1 matches CatalogJsonField::Observed(value) && value == 3));
    assert(result[3].0@ == "eof"@ && (result[3].1 matches CatalogJsonField::Observed(value) && value == 4));
}

pub fn check_snapshot_payload() {
    let result = catalog_snapshot_payload(1u8, 2u8, 3u8, 4u8, 5u8, 6u8, 7u8);
    assert(result[0].0@ == "format"@ && (result[0].1 matches CatalogJsonField::Literal(value) && value@ == "home-backup-catalog-payload-v1"@)); // checks catalog_snapshot_payload_rule with catalog_snapshot_wire_client::check_snapshot_payload in catalog_snapshot_boundary::catalog_snapshot_keeps_original_wire_fields
    assert(result[1].0@ == "source_kind"@ && (result[1].1 matches CatalogJsonField::Literal(value) && value@ == "mongo_snapshot"@));
    assert(result[2].0@ == "run_id"@ && (result[2].1 matches CatalogJsonField::Observed(value) && value == 1));
    assert(result[3].0@ == "identity"@ && (result[3].1 matches CatalogJsonField::Observed(value) && value == 2));
    assert(result[4].0@ == "provenance"@ && (result[4].1 matches CatalogJsonField::Literal(value) && value@ == "operator_claim_requires_external_verification"@));
    assert(result[5].0@ == "observed_start"@ && (result[5].1 matches CatalogJsonField::Observed(value) && value == 3));
    assert(result[6].0@ == "observed_end"@ && (result[6].1 matches CatalogJsonField::Observed(value) && value == 4));
    assert(result[7].0@ == "snapshot"@ && (result[7].1 matches CatalogJsonField::Observed(value) && value == 5));
    assert(result[8].0@ == "scope"@ && (result[8].1 matches CatalogJsonField::Literal(value) && value@ == "all_records_in_three_collections"@));
    assert(result[9].0@ == "page_size"@ && (result[9].1 matches CatalogJsonField::Observed(value) && value == 6));
    assert(result[10].0@ == "collections"@ && (result[10].1 matches CatalogJsonField::Observed(value) && value == 7));
}

pub fn check_snapshot_envelope() {
    let result = catalog_snapshot_envelope(1u8, 2u8);
    assert(result[0].0@ == "format"@ && (result[0].1 matches CatalogJsonField::Literal(value) && value@ == "home-backup-catalog-export-v1"@)); // checks catalog_snapshot_envelope_rule with catalog_snapshot_wire_client::check_snapshot_envelope in catalog_snapshot_boundary::catalog_snapshot_keeps_original_wire_fields
    assert(result[1].0@ == "payload_sha256"@ && (result[1].1 matches CatalogJsonField::Observed(value) && value == 1));
    assert(result[2].0@ == "payload_json"@ && (result[2].1 matches CatalogJsonField::Observed(value) && value == 2));
}
}

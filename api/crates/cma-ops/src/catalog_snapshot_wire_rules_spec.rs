verus! {

pub open spec fn catalog_snapshot_identity_rule<T>(source_revision_claim: T, executable_sha256: T, result: [(&str, CatalogJsonField<T>); 2]) -> bool {
    result[0].0@ == "source_revision_claim"@
        && (result[0].1 matches CatalogJsonField::Observed(value) && value == source_revision_claim)
        && result[1].0@ == "executable_sha256"@
        && (result[1].1 matches CatalogJsonField::Observed(value) && value == executable_sha256)
}

pub open spec fn catalog_snapshot_stamp_rule<T>(time: T, increment: T, session_sha256: T, scope_sha256: T, result: [(&str, CatalogJsonField<T>); 4]) -> bool {
    result[0].0@ == "time"@
        && (result[0].1 matches CatalogJsonField::Observed(value) && value == time)
        && result[1].0@ == "increment"@
        && (result[1].1 matches CatalogJsonField::Observed(value) && value == increment)
        && result[2].0@ == "session_sha256"@
        && (result[2].1 matches CatalogJsonField::Observed(value) && value == session_sha256)
        && result[3].0@ == "scope_sha256"@
        && (result[3].1 matches CatalogJsonField::Observed(value) && value == scope_sha256)
}

pub open spec fn catalog_snapshot_collection_fields_rule<T>(rows: T, count: T, pages: T, eof: T, result: [(&str, CatalogJsonField<T>); 4]) -> bool {
    result[0].0@ == "rows"@
        && (result[0].1 matches CatalogJsonField::Observed(value) && value == rows)
        && result[1].0@ == "count"@
        && (result[1].1 matches CatalogJsonField::Observed(value) && value == count)
        && result[2].0@ == "pages"@
        && (result[2].1 matches CatalogJsonField::Observed(value) && value == pages)
        && result[3].0@ == "eof"@
        && (result[3].1 matches CatalogJsonField::Observed(value) && value == eof)
}

pub open spec fn catalog_snapshot_payload_rule<T>(run_id: T, identity: T, observed_start: T, observed_end: T, snapshot: T, page_size: T, collections: T, result: [(&str, CatalogJsonField<T>); 11]) -> bool {
    result[0].0@ == "format"@
        && (result[0].1 matches CatalogJsonField::Literal(value) && value@ == "home-backup-catalog-payload-v1"@)
        && result[1].0@ == "source_kind"@
        && (result[1].1 matches CatalogJsonField::Literal(value) && value@ == "mongo_snapshot"@)
        && result[2].0@ == "run_id"@
        && (result[2].1 matches CatalogJsonField::Observed(value) && value == run_id)
        && result[3].0@ == "identity"@
        && (result[3].1 matches CatalogJsonField::Observed(value) && value == identity)
        && result[4].0@ == "provenance"@
        && (result[4].1 matches CatalogJsonField::Literal(value) && value@ == "operator_claim_requires_external_verification"@)
        && result[5].0@ == "observed_start"@
        && (result[5].1 matches CatalogJsonField::Observed(value) && value == observed_start)
        && result[6].0@ == "observed_end"@
        && (result[6].1 matches CatalogJsonField::Observed(value) && value == observed_end)
        && result[7].0@ == "snapshot"@
        && (result[7].1 matches CatalogJsonField::Observed(value) && value == snapshot)
        && result[8].0@ == "scope"@
        && (result[8].1 matches CatalogJsonField::Literal(value) && value@ == "all_records_in_three_collections"@)
        && result[9].0@ == "page_size"@
        && (result[9].1 matches CatalogJsonField::Observed(value) && value == page_size)
        && result[10].0@ == "collections"@
        && (result[10].1 matches CatalogJsonField::Observed(value) && value == collections)
}

pub open spec fn catalog_snapshot_envelope_rule<T>(payload_sha256: T, payload_json: T, result: [(&str, CatalogJsonField<T>); 3]) -> bool {
    result[0].0@ == "format"@
        && (result[0].1 matches CatalogJsonField::Literal(value) && value@ == "home-backup-catalog-export-v1"@)
        && result[1].0@ == "payload_sha256"@
        && (result[1].1 matches CatalogJsonField::Observed(value) && value == payload_sha256)
        && result[2].0@ == "payload_json"@
        && (result[2].1 matches CatalogJsonField::Observed(value) && value == payload_json)
}
}

use cma_types::content_digest::order::lex_less;

verus! {
pub open spec fn catalog_snapshot_page_size_rule(requested: u32, result: Result<u32, &str>) -> bool {
    match result {
        Ok(size) => 1 <= requested <= 128 && size == requested,
        Err(error) => (requested == 0 || requested > 128) && error@ == "catalog_export_invalid_limits"@,
    }
}

pub open spec fn catalog_snapshot_collection_rule<T>(expected: &str, count: usize, observed_name: Option<&str>, observed_type: Option<&str>, uuid: Option<&T>, result: Result<&T, &str>) -> bool {
    let qualified = count == 1 && (observed_name matches Some(name) && name@ == expected@)
        && (observed_type matches Some(kind) && kind@ == "collection"@) && uuid is Some;
    match result {
        Ok(identity) => qualified && uuid == Some(identity),
        Err(error) => !qualified && error@ == "catalog_export_schema_unprepared"@,
    }
}

pub open spec fn catalog_snapshot_row_id_rule(previous: Option<&str>, observed: Option<&str>, result: Result<&str, &str>) -> bool {
    match observed {
        None => result matches Err(error) && error@ == "catalog_export_invalid_identity"@,
        Some(id) => {
            let bytes = vstd::utf8::encode_utf8(id@);
            let ordered = bytes.len() > 0 && match previous {
                Some(previous) => lex_less(vstd::utf8::encode_utf8(previous@), bytes),
                None => true,
            };
            match result {
                Ok(value) => ordered && value@ == id@,
                Err(error) => !ordered && error@ == "catalog_export_duplicate_or_unordered_identity"@,
            }
        }
    }
}

pub open spec fn catalog_snapshot_page_charge_rule(total: usize, collection: usize, limit: usize, result: Result<(usize, usize), &str>) -> bool {
    let qualified = total + 1 <= limit && collection < usize::MAX;
    match result {
        Ok((all, current)) => qualified && all == total + 1 && current == collection + 1,
        Err(error) => !qualified && error@ == "catalog_export_limit_exhausted"@,
    }
}

pub open spec fn catalog_snapshot_row_charge_rule(current: CatalogSnapshotBudget, limits: CatalogSnapshotBudget, source: usize, output: usize, result: Result<CatalogSnapshotBudget, &str>) -> bool {
    let rows = current.rows + 1;
    let source_bytes = current.source_bytes + source;
    let output_bytes = current.output_bytes + output;
    let qualified = rows <= limits.rows && source_bytes <= limits.source_bytes && output_bytes <= limits.output_bytes;
    match result {
        Ok(charged) => qualified && charged.rows == rows && charged.source_bytes == source_bytes && charged.output_bytes == output_bytes,
        Err(error) => !qualified && error@ == "catalog_export_limit_exhausted"@,
    }
}

pub open spec fn catalog_snapshot_same_scope_rule(initial: &str, observed: &str, result: Result<(), &str>) -> bool {
    match result {
        Ok(_) => initial@ == observed@,
        Err(error) => initial@ != observed@ && error@ == "catalog_export_scope_changed"@,
    }
}

pub open spec fn catalog_snapshot_size_rule(size: usize, limit: usize, result: Result<(), &str>) -> bool {
    match result {
        Ok(_) => size <= limit,
        Err(error) => size > limit && error@ == "catalog_export_limit_exhausted"@,
    }
}

pub open spec fn catalog_snapshot_defaults_rule(result: CatalogSnapshotDefaults) -> bool {
    result.page_size == 128 && result.pages == 4096 && result.rows == 100_000
        && result.source_bytes == 67_108_864 && result.output_bytes == 16_777_216 && result.timeout_seconds == 60
}

pub open spec fn catalog_snapshot_cursor_rule(result: CatalogSnapshotCursor) -> bool {
    result.snapshot_session && result.key@ == "_id"@ && result.direction == 1
        && result.locale@ == "simple"@ && result.hint@ == "_id_"@ && result.cursor_seconds == 5
        && result.metadata_batch == 2 && result.metadata_milliseconds == 5000
}

pub open spec fn catalog_snapshot_schema_reply_rule<T>(observed: Option<T>, result: Result<T, &str>) -> bool {
    match result {
        Ok(value) => observed == Some(value),
        Err(error) => observed is None && error@ == "catalog_export_schema_unprepared"@,
    }
}

pub open spec fn catalog_snapshot_index_rule(observed: Option<bool>, result: Result<(), &str>) -> bool {
    match result {
        Ok(_) => observed == Some(true),
        Err(error) => observed != Some(true) && error@ == "catalog_export_schema_unprepared"@,
    }
}

pub open spec fn catalog_snapshot_initial_rule(result: CatalogSnapshotInitial) -> bool {
    result.pages == 0 && result.charges.rows == 0 && result.charges.source_bytes == 0
        && result.charges.output_bytes == 0 && result.predecessor is None
}

pub open spec fn catalog_snapshot_cursor_item_rule<R, E>(observed: Option<Result<R, E>>, result: Result<Option<R>, &str>) -> bool {
    match observed {
        Some(Ok(row)) => result == Ok(Some(row)),
        Some(Err(_)) => result matches Err(error) && error@ == "catalog_export_read_failed"@,
        None => result == Ok(None),
    }
}

pub open spec fn catalog_snapshot_cut_rule<T>(observed: Option<T>, result: Result<T, &str>) -> bool {
    match result {
        Ok(time) => observed == Some(time),
        Err(error) => observed is None && error@ == "catalog_export_snapshot_unavailable"@,
    }
}
}

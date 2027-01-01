//! Authorize a permission reply before answering or replaying it.

// formal: blocked — Keep the original lock throughout lookup and restoration. | Per-bridge permission map | A present entry never consults fallback storage and missing evidence refuses the reply. | full_retained_table_refuses_before_receipt_and_keeps_answer_replay
pub fn resolve<T, R, E>(
    cached: Option<T>,
    recovered: Option<&R>,
    missing: impl FnOnce() -> E,
    insert: impl FnOnce(&R) -> Result<T, E>,
) -> Result<T, E> {
    match cached {
        Some(slot) => Ok(slot),
        None => insert(recovered.ok_or_else(missing)?),
    }
}

// formal: blocked — Keep the exact locator spelling and original byte count at both charged and legacy sites. | UTF-8 bounds | Reject an oversized authority before parsing or interpreting it. | locator_ceiling
pub fn within_limit(locator: &str) -> bool {
    locator.len() <= 128 * 1024
}

/// Include every retained locator and scratch allocation before typed admission.
pub struct Layout {
    pub retained: usize,
    pub temporary: usize,
}

// formal: blocked — Count every actual option and UTF-8 field using checked arithmetic. | Serde array and target allocation layout | Charge both temporary wire forms and retained answer slots, including malformed options in the count, before decoding. | permission_boundaries
pub fn layout(params: &serde_json::Value) -> Option<Layout> {
    let options = params.get("options").and_then(serde_json::Value::as_array);
    let count = options.map_or(0, Vec::len);
    let strings = options.into_iter().flatten().try_fold(
        params
            .get("sessionId")
            .and_then(serde_json::Value::as_str)
            .map_or(0, str::len),
        |sum, option| {
            sum.checked_add(
                option
                    .get("optionId")
                    .and_then(serde_json::Value::as_str)
                    .map_or(0, str::len),
            )
        },
    )?;
    // JSON escaping uses at most six bytes per UTF-8 byte. The fixed keys,
    // kind strings and punctuation use fewer than 128 bytes per option;
    // the already validated serialized correlation uses at most 256.
    let encoded = strings
        .checked_mul(6)
        .and_then(|bytes| count.checked_add(1)?.checked_mul(128)?.checked_add(bytes))
        .and_then(|bytes| bytes.checked_add(256))?;
    let retained = encoded
        .checked_mul(2)
        .and_then(|bytes| bytes.checked_add(64))?;
    let temporary = count
        .checked_mul(3)
        .map(|slots| slots.max(4))
        .and_then(|slots| slots.checked_mul(size_of::<String>() + size_of::<usize>()))
        .and_then(|bytes| bytes.checked_add(strings))
        .and_then(|bytes| bytes.checked_add(encoded.checked_mul(3)?))?;
    Some(Layout {
        retained,
        temporary,
    })
}

// formal: blocked — Read the supplied permission route before any cached answer lookup. | Permission locator decoder | Hold the caller's original admitted storage while validating the exact route. | cancelled_blocked_permission_reply_keeps_first_answer_and_socket_storage_until_drop
pub fn validate_locator<L, T, E>(
    locator: Option<&L>,
    raw: impl Fn(&L) -> &str,
    invalid: impl FnOnce() -> E,
    restore: impl FnOnce(&L) -> Result<T, E>,
) -> Result<Option<T>, E> {
    match locator {
        Some(id) if within_limit(raw(id)) => restore(id).map(Some),
        Some(_) => Err(invalid()),
        None => Ok(None),
    }
}

verus! {

pub open spec fn cache_use_rule(id_bytes: Option<usize>, row_bytes: usize, result: CacheUse) -> bool {
    let named = id_bytes matches Some(bytes) && bytes <= 512;
    match result {
        CacheUse::Bypass => !named,
        CacheUse::Replace => named && row_bytes > 256 * 1024,
        CacheUse::Keep => named && row_bytes <= 256 * 1024,
    }
}

pub open spec fn entry_live_rule(remaining_ns: u128, result: bool) -> bool {
    result <==> remaining_ns != 0
}

// The same revision is not enough. A row beside the revision may have changed.
#[verifier::prophetic]
pub open spec fn observation_reuse_rule<'a, F: Fn(&'a [u8], &'a [u8]) -> bool>(
    kept: Option<(u128, &'a [u8])>, row: &'a [u8], equal: F, reuse: bool,
) -> bool {
    match kept {
        None => !reuse,
        Some((remaining_ns, bytes)) => if remaining_ns == 0 { !reuse } else { equal.ensures((bytes, row), reuse) },
    }
}

pub open spec fn cache_admission_rule(
    entries: usize, bytes: usize, size: &EntrySize, result: Option<usize>,
) -> bool {
    let charge = size.row + size.id + size.agent + size.sandbox + size.conversation;
    match result {
        Some(admitted) => admitted == charge && entries < 1024 && bytes + charge <= 16 * 1024 * 1024,
        None => entries >= 1024 || bytes + charge > 16 * 1024 * 1024,
    }
}

pub open spec fn pass_clears_rule(complete: bool, result: bool) -> bool {
    result <==> !complete
}

}

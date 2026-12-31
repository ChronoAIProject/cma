use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn attempt_readable_rule(gap: bool, index: u32, limit: u32, result: bool) -> bool {
    result <==> (!gap && 1 <= index <= limit)
}

pub open spec fn attempt_complete_rule(record: &[u8], request: &[u8], result: bool) -> bool {
    result <==> (crate::enforcement::same_bytes(record@, request@))
}

pub open spec fn interrupted_write_rule(record: &[u8], request: &[u8], result: bool) -> bool {
    result <==> (record@.len() < request@.len() && crate::enforcement::matches_at(request@, record@, 0))
}

pub open spec fn attempt_available_rule(count: u32, limit: u32, result: bool) -> bool {
    result <==> (count as int + 1 <= limit)
}

pub open spec fn search_fits_rule(first: usize, probes: usize, result: bool) -> bool {
    result <==> (first as int + probes <= usize::MAX)
}

pub open spec fn allocation_matches_rule(record: &[u8], canonical: Option<&[u8]>, result: bool) -> bool {
    result <==> (canonical is Some && crate::enforcement::same_bytes(record@, canonical->Some_0@))
}

pub open spec fn proof_file_rule(regular: bool, symlink: bool, size: u64, result: bool) -> bool {
    result <==> (!(symlink || !regular || size > 4096))
}

pub open spec fn proof_request_rule(stored: &str, requested: &str, result: bool) -> bool {
    result <==> (stored@ == requested@)
}

pub open spec fn proof_digest_rule(digest: &[u8], result: bool) -> bool {
    result <==> (crate::enforcement::lowercase_hex(digest@, 64))
}

pub open spec fn legacy_evidence_rule(candidate: bool, previous: bool, comparison: bool, tree: bool, result: bool) -> bool {
    result <==> (!(candidate || previous || comparison || tree))
}

pub open spec fn recoverable_attempt_rule(count: u32, interrupted: bool, result: bool) -> bool {
    result <==> (count > 0 && !interrupted)
}

pub open spec fn published_tree_rule(installed: bool, displaced: bool, result: bool) -> bool {
    result <==> (!(!installed && !displaced))
}

pub open spec fn tree_evidence_rule(actual: Option<&str>, expected: &str, result: bool) -> bool {
    result <==> (actual is Some && actual->Some_0@ == expected@)
}

pub open spec fn isolation_binding_rule(name: &str, prefix: &str, numbered: Option<&str>, saved: &str, original: &str, result: bool) -> bool {
    result <==> (saved@ == original@ && (name@ == prefix@ || (numbered is Some && numbered->Some_0@ == name@)))
}

pub open spec fn isolation_retired_rule(isolated: bool, reclaim: bool, result: bool) -> bool {
    result <==> (!( !isolated || !reclaim ))
}
}

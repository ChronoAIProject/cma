use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn media_source_window(expiry: i64, now: u64, generation: Option<u64>, result: bool) -> bool {
    let in_window = now as int + 1 <= expiry as int;
    let nonzero_generation = match generation { Some(generation) => generation > 0, None => true };
    &&& result ==> in_window
    &&& result ==> nonzero_generation
    &&& in_window && nonzero_generation ==> result
}

pub open spec fn media_parent_source(
    has_continuation: bool, external_event: bool, revision: Option<u64>, authority: Seq<u8>, result: bool,
) -> bool {
    let root_event = !has_continuation && external_event;
    let binding_prefix = seq![b'b', b'i', b'n', b'd', b'i', b'n', b'g', b':'];
    let current_revision = match revision { Some(revision) => revision > 0, None => false };
    &&& result ==> root_event && current_revision
    &&& result ==> binding_prefix.is_prefix_of(authority)
    &&& root_event && current_revision && binding_prefix.is_prefix_of(authority) ==> result
}


pub open spec fn media_binding_suffix_rule(authority: &str, result: Option<&str>) -> bool {
    let prefix = seq![b'b', b'i', b'n', b'd', b'i', b'n', b'g', b':'];
    let bytes = authority.spec_bytes();
    match result {
        Some(suffix) => prefix.is_prefix_of(bytes)
            && suffix.spec_bytes() == bytes.subrange(prefix.len() as int, bytes.len() as int),
        None => !prefix.is_prefix_of(bytes),
    }
}

} // verus!

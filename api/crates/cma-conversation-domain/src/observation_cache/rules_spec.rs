verus! {

pub open spec fn cache_keys_equal_rule(left: &[u8], right: &[u8], equal: bool) -> bool {
    equal <==> left@ == right@
}

pub open spec fn cache_entry_key<T>(entries: Seq<(Vec<u8>, T, usize)>, index: int) -> Seq<u8> {
    entries[index].0@
}

pub open spec fn cache_key_position_rule<T>(
    entries: Seq<(Vec<u8>, T, usize)>, key: Seq<u8>, found: Option<usize>,
) -> bool {
    match found {
        Some(index) => index < entries.len() && cache_entry_key(entries, index as int) == key
            && (forall|i: int| 0 <= i < index ==> cache_entry_key(entries, i) != key),
        None => forall|i: int| 0 <= i < entries.len() ==> cache_entry_key(entries, i) != key,
    }
}

pub open spec fn cache_needs_eviction_rule(held: usize, added: usize, pages: usize, evict: bool) -> bool {
    !evict <==> held as int + added as int <= 64 * 1024 * 1024 && pages < 256
}

}

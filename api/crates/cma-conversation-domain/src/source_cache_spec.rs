verus! {

pub open spec fn cache_eviction_rule(used: usize, added: usize, pages: usize, evicts: bool) -> bool {
    evicts <==> used + added > 67_108_864 || pages >= 256
}

pub open spec fn cacheable_page_rule(bytes: usize, rows: usize, kept: bool) -> bool {
    kept <==> bytes <= 4_194_304 && rows <= 201
}

}

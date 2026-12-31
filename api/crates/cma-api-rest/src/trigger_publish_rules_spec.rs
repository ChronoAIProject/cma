verus! {

pub open spec fn public_preview_cache_rule(status: u16, result: bool) -> bool {
    result <==> status == 200 || status == 404
}

}

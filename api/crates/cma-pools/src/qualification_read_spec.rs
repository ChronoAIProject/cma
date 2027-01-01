verus! {

pub open spec fn qualified_target_id_rule(pool_id: &str, result: &str) -> bool {
    result@ == pool_id@
}

}

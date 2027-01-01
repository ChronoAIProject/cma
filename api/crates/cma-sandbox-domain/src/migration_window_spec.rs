verus! {

pub open spec fn migration_window_rule(issued: i64, expires: i64, now: i64, result: bool) -> bool {
    result == (issued <= now <= expires && expires as int - issued as int <= 30_000)
}

}

verus! {

pub open spec fn home_watch_binding_uid_rule(
    actual: Option<&str>, expected: &str, result: HomeWatchIdentity,
) -> bool {
    match (actual, result) {
        (Some(actual), HomeWatchIdentity::Original) => actual@.len() > 0 && actual@ == expected@,
        (Some(actual), HomeWatchIdentity::Changed) => actual@.len() > 0 && actual@ != expected@,
        (Some(actual), HomeWatchIdentity::Missing) => actual@.len() == 0,
        (None, HomeWatchIdentity::Missing) => true,
        _ => false,
    }
}

pub open spec fn home_watch_can_read_rule(watch_only: bool, result: bool) -> bool {
    result <==> !watch_only
}

pub open spec fn home_watch_clears_cursor_rule(code: u16, result: bool) -> bool {
    result <==> code == 410
}

pub open spec fn home_watch_volume_matches_rule(name: &str, expected: &str, result: bool) -> bool {
    result <==> name@ == expected@
}

}

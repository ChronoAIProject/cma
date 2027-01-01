verus! {

pub open spec fn reconcile_value_matches_rule(actual: Option<&str>, retained: &str, result: bool) -> bool {
    result <==> match actual { Some(actual) => actual@ == retained@, None => false }
}

}

verus! {

pub open spec fn adopted_image_matches_rule(expected: Option<&str>, rendered: &str, result: bool) -> bool {
    result <==> (expected.is_none() || expected.unwrap()@ == rendered@)
}

}

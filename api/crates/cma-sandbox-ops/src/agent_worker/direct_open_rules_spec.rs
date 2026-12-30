verus! {

pub open spec fn direct_open_hydration_rule(
    unavailable_message: Option<&[u8]>, result: bool,
) -> bool {
    result <==> (unavailable_message.is_some()
        && crate::rules::prefix_matches(unavailable_message.unwrap()@, b"unknown runtime "@))
}

}

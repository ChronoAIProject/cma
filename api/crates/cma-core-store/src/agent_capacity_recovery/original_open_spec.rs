verus! {

pub open spec fn recovery_numbered_open_rule(effect_key: &str, conventional_key: &str, needed: bool) -> bool {
    needed == (effect_key@ != conventional_key@)
}

pub open spec fn recovery_original_open_rule(
    current: RetainedOpenFields,
    retained: RetainedOpenFields,
    current_conversation: Option<&str>,
    expected_conversation: &str,
    allowed: bool,
) -> bool {
    let same_conversation = current_conversation matches Some(value) && value@ == expected_conversation@;
    let same_receipt = (current.effect_key@, current.request_digest@, current.completed_at@)
        == (retained.effect_key@, retained.request_digest@, retained.completed_at@);
    allowed == (same_conversation && same_receipt)
}

}

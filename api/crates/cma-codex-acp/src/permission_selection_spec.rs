verus! {

pub open spec fn permission_selection_rule(
    selected: bool,
    option: Option<&str>,
    result: &str,
) -> bool {
    let name = if option.is_some() { option->Some_0@ } else { ""@ };
    let once = selected && name == "approved"@;
    let session = selected && name == "approved_for_session"@;
    let refused = selected && (name == "abort"@ || name == "denied"@);
    &&& (result@ == "accept"@ <==> once)
    &&& (result@ == "acceptForSession"@ <==> session)
    &&& (result@ == "decline"@ <==> refused)
    &&& (result@ == "cancel"@ <==> !(once || session || refused))
}

pub open spec fn observed_permission_rule(outcome: Option<&str>, option: Option<&str>, result: &str) -> bool {
    permission_selection_rule(outcome matches Some(text) && text@ == "selected"@, option, result)
}

}

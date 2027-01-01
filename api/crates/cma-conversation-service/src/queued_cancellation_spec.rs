use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn agent_octet(value: u8) -> bool {
    48 <= value <= 57 || 65 <= value <= 90 || 97 <= value <= 122 || value == 45 || value == 95
}

pub open spec fn agent_component_rule(id: &[u8], result: bool) -> bool {
    result <==> 1 <= id@.len() <= 256
        && forall|j: int| 0 <= j < id@.len() ==> agent_octet(#[trigger] id@[j])
}

pub open spec fn operation_path_rule(method: &str, collection: &str, response: &str, operation: &str, extra: Option<&str>, result: bool) -> bool {
    result <==> method@ == "POST"@ && collection@ == "responses"@ && response@.len() > 0
        && operation@ == "queued-cancellation"@ && extra is None
}

pub open spec fn local_retry_rule(instance: &str, owner: &str, result: bool) -> bool {
    result <==> owner@ == instance@
}

pub open spec fn cancellation_step_rule(needs_owner: bool, buffered: bool, result: CancellationStep) -> bool {
    &&& (result is Final <==> !needs_owner)
    &&& (result is NoCapacity <==> needs_owner && !buffered)
    &&& (result is ResolveOwner <==> needs_owner && buffered)
}
}

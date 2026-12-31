use cma_conversation_service::queued_cancellation::{
    agent_component, agent_octet, cancellation_step, local_retry, operation_path, CancellationStep,
};

verus! {

pub fn check_agent_component(id: &[u8]) {
    let actual = agent_component(id);
    let good = agent_component(&[b'a', b'_', b'Z', b'-', b'9']);
    let bad = agent_component(&[b'.']);
    let empty = agent_component(&[]);
    assert(good && !bad && !empty && (actual ==> 1 <= id@.len() <= 256)); // checks agent_component_rule with check_agent_component in queued_cancellation_boundaries
}

pub fn check_operation_path(method: &str, collection: &str, response: &str, operation: &str, extra: Option<&str>) {
    let actual = operation_path(method, collection, response, operation, extra);
    proof { reveal_strlit("a"); reveal_strlit(""); }
    let right = operation_path("POST", "responses", "a", "queued-cancellation", None);
    let missing = operation_path("POST", "responses", "", "queued-cancellation", None);
    let slash = operation_path("POST", "responses", "a", "queued-cancellation", Some(""));
    assert(right && !missing && !slash && (actual <==> method@ == "POST"@ && collection@ == "responses"@ && response@.len() > 0 && operation@ == "queued-cancellation"@ && extra is None)); // checks operation_path_rule with check_operation_path in queued_cancellation_boundaries
}

pub fn check_local_retry(instance: &str, owner: &str) {
    let actual = local_retry(instance, owner);
    proof { reveal_strlit("p"); reveal_strlit("q"); }
    let here = local_retry("p", "p");
    let peer = local_retry("p", "q");
    assert(here && !peer && (actual <==> owner@ == instance@)); // checks local_retry_rule with check_local_retry in queued_cancellation_boundaries
}

pub fn check_cancellation_step(needs_owner: bool, buffered: bool) {
    let actual = cancellation_step(needs_owner, buffered);
    let resolved = cancellation_step(false, false);
    let rejected = cancellation_step(true, false);
    let forward = cancellation_step(true, true);
    assert(resolved is Final && rejected is NoCapacity && forward is ResolveOwner && (actual is Final <==> !needs_owner) && (actual is ResolveOwner <==> needs_owner && buffered)); // checks cancellation_step_rule with check_cancellation_step in queued_cancellation_boundaries
}
}

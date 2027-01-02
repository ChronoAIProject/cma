use cma_sandbox_ops::agent_skills::http_rules::ornn_status;
use vstd::prelude::*;

verus! {

pub fn check_ornn_status_rule(code: u16) {
    let absent = ornn_status(404);
    assert(absent is Absent); // checks ornn_status_rule with agent_skill_http_client::check_ornn_status_rule in agent_skill_http::ornn_status_preserves_success_and_refusal_classes
    let result = ornn_status(code);
    assert(result is Success <==> 200 <= code < 300);
    assert(result is Absent <==> code == 403 || code == 404);
    assert(result is Unavailable <==> 500 <= code < 600 || code == 401 || code == 408 || code == 429);
    let bad = ornn_status(400);
    assert(bad is Invalid);
    let late = ornn_status(599);
    assert(late is Unavailable);
}

}

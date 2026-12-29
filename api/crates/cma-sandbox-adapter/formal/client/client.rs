use cma_sandbox_adapter::{
    classify_scheduler_reason, matches_edge, native_pool_write_parts, native_pool_write_rule,
    record_class, scheduler_class_step, scheduler_edge_rule, scheduler_reason_rule, Edge,
};
use vstd::prelude::*;

verus! {

pub fn check_scheduler_edge(text: &[u8], expected: &[u8], edge: Edge) {
    let matched = matches_edge(text, expected, edge);
    let ghost offset = match edge {
        Edge::Start => 0,
        Edge::End => text@.len() as int - expected@.len() as int,
    };
    let ghost mismatch = exists |i: int| 0 <= i < expected@.len()
        && text@[offset + i] != #[trigger] expected@[i];
    let ghost fits = expected@.len() <= text@.len();
    assert(matched == (fits && !mismatch)); // checks scheduler_edge_rule with check_scheduler_edge in scheduler_reason_patterns_respect_exact_edges
}

proof fn scheduler_edge_literals() {
    assert(scheduler_edge_rule(seq![b'"'], seq![b'"'], Edge::End));
    assert(!scheduler_edge_rule(seq![b'"'], seq![b'"', b' '], Edge::End));
    assert(scheduler_edge_rule(seq![b'"', b' '], seq![b'"'], Edge::Start));
    assert(!scheduler_edge_rule(seq![b'"', b' '], seq![b'"'], Edge::End)) by {
        let text: Seq<u8> = seq![b'"', b' '];
        let expected: Seq<u8> = seq![b'"'];
        assert(text.len() == 2 && expected.len() == 1);
        let offset = text.len() as int - expected.len() as int;
        assert(offset == 1);
        assert(text[offset] == b' ' && expected[0] == b'"');
        if scheduler_edge_rule(text, expected, Edge::End) {
            assert(text[offset] == expected[0]);
        }
    };
}

pub fn check_scheduler_reason(reason: &str) {
    let label = classify_scheduler_reason(reason);
    proof {
        reveal_strlit("cpu");
        reveal_strlit("memory");
        reveal_strlit("volume");
        reveal_strlit("placement");
        reveal_strlit("quota");
    }
    assert((label == Some("cpu")) == (reason@ == "Insufficient cpu"@)); // checks scheduler_reason_rule with check_scheduler_reason in names_every_recognized_scheduler_reason
}

proof fn scheduler_reason_literals() {
    reveal_strlit("Insufficient cpu");
    reveal_strlit("Insufficient memory");
    assert(scheduler_reason_rule("Insufficient cpu", Some("cpu")));
    assert(scheduler_reason_rule("Insufficient memory", Some("memory")));
}

pub fn check_scheduler_class_step() {
    let mut reported = Vec::new();
    reported.push("quota");
    proof {
        reveal_strlit("quota");
        reveal_strlit("cpu");
    }

    record_class(&mut reported, "Insufficient cpu");
    assert(reported@ =~= seq!["quota", "cpu"]); // checks scheduler_class_step with check_scheduler_class_step in scheduler_summary_keeps_first_seen_classes_and_ignores_preemption

    record_class(&mut reported, "Insufficient cpu");
    assert(reported@ =~= seq!["quota", "cpu"]);
}

proof fn scheduler_class_step_literals() {
    let empty = Seq::<&str>::empty();
    let seen = empty.push("cpu");
    assert(scheduler_reason_rule("Insufficient cpu", Some("cpu")));
    assert(scheduler_class_step(empty, "Insufficient cpu", seen));
    assert(seen.len() == 1 && seen[0]@ == "cpu"@);
    assert(scheduler_class_step(seen, "Insufficient cpu", seen));
}

pub fn check_native_pool_write(method: &str, version: Option<&str>, resource: Option<&str>) {
    let single = native_pool_write_parts(method, version, resource);
    let ghost allowed = method@ == "PATCH"@ || method@ == "DELETE"@
        || method@ == "POST"@ || method@ == "PUT"@;
    let ghost route = match (version, resource) {
        (Some(version), Some(resource)) => {
            version@ == "extensions.agents.x-k8s.io/v1beta1"@
                && (resource@ == "sandboxtemplates"@ || resource@ == "sandboxclaims"@
                    || resource@ == "sandboxwarmpools"@)
        },
        _ => false,
    };
    assert(single == (allowed && route)); // checks native_pool_write_rule with check_native_pool_write in classifies_native_pool_mutations_for_each_method_and_resource
}

proof fn native_pool_write_literals() {
    reveal_strlit("POST");
    reveal_strlit("PUT");
    reveal_strlit("PATCH");
    reveal_strlit("DELETE");
    reveal_strlit("patch");
    let version = Some("extensions.agents.x-k8s.io/v1beta1");
    assert(native_pool_write_rule("DELETE", version, Some("sandboxtemplates")));
    assert(!native_pool_write_rule("patch", version, Some("sandboxtemplates")));
    assert(!native_pool_write_rule("DELETE", version, None));
    assert(!native_pool_write_rule("DELETE", None, Some("sandboxtemplates")));
}

pub fn check_single_dispatch_rule(marked: bool, pool: bool) {
    use cma_sandbox_adapter::{single_dispatch_required, single_dispatch_rule};
    let required = single_dispatch_required(marked, pool);
    assert(!required == (!marked && !pool)); // checks single_dispatch_rule with check_single_dispatch_rule in native_retry_layer_preserves_single_dispatch_and_other_retries
    assert(single_dispatch_rule(true, false, true));
    assert(single_dispatch_rule(false, true, true));
    assert(!single_dispatch_rule(true, true, false));
    assert(single_dispatch_rule(false, false, false));
}

}

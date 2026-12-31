use cma_sandbox_adapter::v2_trace::{PoolWriteDecision, ProviderWrite, PoolReconcileTrace};
use cma_sandbox_adapter::v2_trace::settle_pool_create;
use cma_sandbox_adapter::CreateDisposition;
use vstd::prelude::*;

verus! {

pub fn check_pool_write_label() {
    let result = ProviderWrite::PoolPatch.as_str();
    assert(result@ == "pool_patch"@); // checks write_label_rule with native_pool_trace::check_pool_write_label in pool_trace::pool_trace_retains_attempt_order_and_unanswered_tail
}

pub fn check_pool_decision_label() {
    let decision = PoolWriteDecision::Written { pool_uid: None };
    let label = decision.as_str();
    assert(label@ == "written"@); // checks pool_decision_label_rule with native_pool_trace::check_pool_decision_label in pool_trace::pool_deletion_precedes_a_newer_fence_and_equality_allows_replay
}

pub fn check_pool_decision_uid(uid: String) {
    let ghost bytes = uid@;
    let decision = PoolWriteDecision::Written { pool_uid: Some(uid) };
    let observed = decision.pool_uid();
    assert(observed.is_some() && observed->Some_0@ == bytes); // checks pool_decision_uid_rule with native_pool_trace::check_pool_decision_uid in pool_trace::pool_deletion_precedes_a_newer_fence_and_equality_allows_replay
}

pub fn check_pool_observed_fence() {
    let decision = PoolWriteDecision::RefusedStaleFence { pool_uid: None, held_fence: 7, observed_fence: 11 };
    let observed = decision.observed_fence();
    assert(observed == Some(11u64)); // checks pool_observed_fence_rule with native_pool_trace::check_pool_observed_fence in pool_trace::pool_deletion_precedes_a_newer_fence_and_equality_allows_replay
}

pub fn check_pool_create_sent() {
    
    let mut trace = PoolReconcileTrace { writes_attempted: Vec::new(), pool: None, creates_unanswered: Vec::new() };
    trace.create_sent(ProviderWrite::PoolCreate);
    let ghost exact = trace.writes_attempted@ =~= seq![ProviderWrite::PoolCreate]
        && trace.creates_unanswered@ =~= seq![ProviderWrite::PoolCreate] && trace.pool.is_none();
    assert(exact); // checks pool_create_sent_rule with native_pool_trace::check_pool_create_sent in pool_trace::pool_trace_retains_attempt_order_and_unanswered_tail
}


pub fn check_pool_create_trace(
    mut pending: Vec<ProviderWrite>, create: ProviderWrite, disposition: CreateDisposition,
) {
    let ghost prior = pending@;
    settle_pool_create(&mut pending, create, disposition);
    let ghost clears = prior.len() != 0 && prior[prior.len() - 1] == create
        && !(disposition is Unanswered);
    let ghost kept = if clears { prior.len() - 1 } else { prior.len() as int };
    assert(pending@.len() == kept && pending@ =~= prior.take(kept)); // checks pool_create_trace_rule with native_pool_trace::check_pool_create_trace in pool_trace::pool_trace_retains_attempt_order_and_unanswered_tail
    let mut two = Vec::new();
    two.push(ProviderWrite::PoolCreate);
    two.push(ProviderWrite::TemplateCreate);
    settle_pool_create(&mut two, ProviderWrite::PoolCreate, CreateDisposition::Applied);
    assert(two@ =~= seq![ProviderWrite::PoolCreate, ProviderWrite::TemplateCreate]);
    settle_pool_create(&mut two, ProviderWrite::TemplateCreate, CreateDisposition::Unanswered);
    assert(two@ =~= seq![ProviderWrite::PoolCreate, ProviderWrite::TemplateCreate]);
    settle_pool_create(&mut two, ProviderWrite::TemplateCreate, CreateDisposition::Refused);
    assert(two@ =~= seq![ProviderWrite::PoolCreate]);
}

pub fn check_pool_write_refusal(uid: Option<String>, deleting: bool, held: u64, seen: Option<u64>) {
    let ghost original = uid;
    let result = PoolWriteDecision::refusal(uid, deleting, held, seen);
    let ghost stale = seen is Some && seen->Some_0 > held;
    assert((result is None) <==> (!deleting && !stale)); // checks pool_write_refusal_rule with native_pool_trace::check_pool_write_refusal in pool_trace::pool_deletion_precedes_a_newer_fence_and_equality_allows_replay
    assert(deleting ==> result == Some(PoolWriteDecision::RefusedDeleting { pool_uid: original }));
    assert(!deleting && stale ==> result == Some(PoolWriteDecision::RefusedStaleFence {
        pool_uid: original, held_fence: held, observed_fence: seen->Some_0,
    }));
    let same = PoolWriteDecision::refusal(None, false, 8, Some(8));
    let gone = PoolWriteDecision::refusal(None, true, 8, Some(9));
    assert(same is None && gone == Some(PoolWriteDecision::RefusedDeleting { pool_uid: None }));
}


pub fn check_pool_trace_rendering() {
    let empty = PoolReconcileTrace { writes_attempted: Vec::new(), pool: None, creates_unanswered: Vec::new() };

    let label = empty.writes_label();
    assert(label@ == "none"@);
    let mut trace = empty;
    trace.create_sent(ProviderWrite::NetworkPolicyCreate);
    trace.create_sent(ProviderWrite::PoolCreate);
    trace.create_sent(ProviderWrite::PoolPatch);
    let attempts = trace.writes_label();
    proof {
        reveal_strlit("networkpolicy_create");
        reveal_strlit("pool_create");
        reveal_strlit("pool_patch");
        reveal_strlit("networkpolicy_create,pool_create,pool_patch");
        reveal_with_fuel(cma_sandbox_adapter::v2_trace::pool_trace_labels, 4);
    }
    assert(attempts@ =~= "networkpolicy_create"@ + seq![','] + "pool_create"@ + seq![','] + "pool_patch"@); // checks pool_trace_rendering_rule with native_pool_trace::check_pool_trace_rendering in pool_trace::pool_trace_retains_attempt_order_and_unanswered_tail
}

}

use cma_conversation_service::ingress::{
    eligible_proof, preserve_body_budget, preview_reuse, refused_observer,
};

verus! {

pub fn check_eligible_proof(count: usize, length: usize) {
    let actual = eligible_proof(count, length);
    let exact = eligible_proof(1, 4096);
    let long = eligible_proof(1, 4097);
    let multiple = eligible_proof(2, 1);
    let missing = eligible_proof(0, 0);
    assert(exact && !long && !multiple && !missing && (actual <==> count == 1 && length <= 4096)); // checks eligible_proof_rule with check_eligible_proof in ingress_boundaries
}

pub fn check_preview_reuse(proof_count: usize) {
    let actual = preview_reuse(proof_count);
    let local = preview_reuse(0);
    let peer = preview_reuse(1);
    assert(local && !peer && (actual <==> proof_count == 0)); // checks preview_reuse_rule with check_preview_reuse in ingress_boundaries
}

pub fn check_preserve_body_budget(signed: bool, mixed: bool, observation: bool) {
    let actual = preserve_body_budget(signed, mixed, observation);
    let combined = preserve_body_budget(true, true, true);
    let ordinary = preserve_body_budget(true, false, false);
    let observed = preserve_body_budget(true, false, true);
    let unsigned = preserve_body_budget(false, true, false);
    assert(combined && ordinary && !observed && !unsigned && (actual <==> signed && !(observation && !mixed))); // checks preserve_body_budget_rule with check_preserve_body_budget in ingress_boundaries
}

pub fn check_refused_observer(mixed: bool, observation: bool) {
    let actual = refused_observer(mixed, observation);
    let observer = refused_observer(false, true);
    let combined = refused_observer(true, true);
    let ordinary = refused_observer(false, false);
    assert(observer && !combined && !ordinary && (actual <==> observation && !mixed)); // checks refused_observer_rule with check_refused_observer in ingress_boundaries
}
}

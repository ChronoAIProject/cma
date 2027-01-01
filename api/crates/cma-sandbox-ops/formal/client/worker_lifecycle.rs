use cma_sandbox_ops::worker::lifecycle::{pause_rules::*, revive::*, update_quiescence::*};

verus! {

pub fn check_pause_publication_rule(binding: PauseBinding<'_>, home: &str) {
    let original = pause_publication_allowed(true, Some(binding), binding, Some(home), home);
    assert(original);
    let foreign = pause_publication_allowed(true, Some(binding), binding, Some("other-home"), "home");
    assert(!foreign); // checks pause_publication_rule with check_pause_publication_rule in worker_lifecycle::pause_publication_rule
    let original = pause_publication_allowed(true, Some(binding), binding, Some("home"), "home");
    assert(original);
    let absent = pause_publication_allowed(true, None, binding, Some("home"), "home");
    assert(!absent);
}

pub fn check_cancelled_pause_rule(
    observed: CancelledPauseObservation<'_>, target: CancelledPauseTarget<'_>,
) {
    let ghost boot = observed.boot_id;
    let ghost original = target.boot_id;
    let allowed = cancelled_pause_allowed(observed, target);
    assert(allowed ==> boot.is_some() && boot.unwrap()@ == original@); // checks cancelled_pause_rule with check_cancelled_pause_rule in worker_lifecycle::cancelled_pause_rule
    let target = CancelledPauseTarget {
        sandbox_id: "sandbox", runtime_id: "runtime", boot_id: "original", generation: 7, home_identity: "home",
    };
    let observed = CancelledPauseObservation {
        sandbox_id: "sandbox", pausing: true, runtime_id: "runtime", boot_id: Some("replacement"),
        generation: Some(7), home_identity: Some("home"),
    };
    let result = cancelled_pause_allowed(observed, target);
    assert(!result);
    let target = CancelledPauseTarget {
        sandbox_id: "sandbox", runtime_id: "runtime", boot_id: "original", generation: 7, home_identity: "home",
    };
    let observed = CancelledPauseObservation {
        sandbox_id: "sandbox", pausing: true, runtime_id: "runtime", boot_id: Some("original"),
        generation: Some(7), home_identity: Some("home"),
    };
    let result = cancelled_pause_allowed(observed, target);
    assert(result);
}

pub fn check_recorded_image_rule(recorded: Option<&str>, admitted: &str) {
    let selection = select_recorded_image(recorded, admitted);
    assert(selection.is_some() ==> selection == recorded);
    let mismatch = select_recorded_image(Some("recorded"), "released");
    assert(mismatch.is_none()); // checks recorded_image_rule with check_recorded_image_rule in worker_lifecycle::revive_recorded_image_rule
    let matched = select_recorded_image(Some("recorded"), "recorded");
    assert(matched == Some("recorded"));
}

pub fn check_revive_generation_rule(image: &str, source: u64, successor: u64) {
    let admitted = admits_successor(image, source, successor);
    assert(admitted ==> source < successor); // checks revive_generation_rule with check_revive_generation_rule in worker_lifecycle::revive_generation_rule
    proof {
        reveal_strlit("recorded");
        reveal_strlit("");
    }
    let same = admits_successor("recorded", 9, 9);
    assert(!same);
    let next = admits_successor("recorded", 9, 10);
    assert(next);
    let empty = admits_successor("", 9, 10);
    assert(!empty);
}

pub fn check_stopped_predecessor_rule(source: RetainedSource<'_>, observed: StoppedPredecessor<'_>) {
    proof { reveal_strlit("v1"); }
    let ghost recorded_image = source.image;
    let ghost observed_image = observed.image;
    let matched = stopped_predecessor_matches(source, observed);
    assert(matched ==> recorded_image.is_some() && recorded_image.unwrap()@ == observed_image@); // checks stopped_predecessor_rule with check_stopped_predecessor_rule in worker_lifecycle::stopped_predecessor_rule
    let source = RetainedSource { uid: "owner", generation: 7, home_identity: Some("home"), image: Some("recorded") };
    let observed = StoppedPredecessor { uid: "owner", generation: 7, home_identity: "home", image: "released", resource_version: "v1" };
    let result = stopped_predecessor_matches(source, observed);
    assert(!result);
    let source = RetainedSource { uid: "owner", generation: 7, home_identity: Some("home"), image: Some("recorded") };
    let observed = StoppedPredecessor { uid: "owner", generation: 7, home_identity: "home", image: "recorded", resource_version: "v1" };
    let result = stopped_predecessor_matches(source, observed);
    assert(result);
}

pub fn check_admits_update_quiescence_rule(observed: &str, claimed: &str, same: bool) {
    let admitted = admits_update_quiescence(true, observed, claimed, true, true, same);
    assert(admitted ==> (observed@ == claimed@ && same)); // checks admits_update_quiescence_rule with check_admits_update_quiescence_rule in worker_lifecycle::update_quiescence_rule
    let stale = admits_update_quiescence(true, "sandbox", "sandbox", true, true, false);
    assert(!stale);
    let current = admits_update_quiescence(true, "sandbox", "sandbox", true, true, true);
    assert(current);
}

pub fn check_pause_authority_rule(claim: &str, observed: &str, phase: bool) {
    let allowed = pause_authority_matches(true, claim, observed, true, phase, true);
    assert(allowed ==> phase && claim@ == observed@); // checks pause_authority_rule with check_pause_authority_rule in worker_lifecycle::pause_authority_rule
    let executing = pause_authority_matches(true, "sandbox", "sandbox", true, true, true);
    assert(executing);
    let wrong_phase = pause_authority_matches(true, "sandbox", "sandbox", true, false, true);
    assert(!wrong_phase);
}

pub fn check_revive_authority_rule(claim: &str, observed: &str, live: bool) {
    let allowed = revive_authority_matches(true, claim, observed, 7, 7, 7, live);
    assert(allowed ==> !live && claim@ == observed@); // checks revive_authority_rule with check_revive_authority_rule in worker_lifecycle::revive_authority_rule
    let exact = revive_authority_matches(true, "sandbox", "sandbox", 7, 7, 7, false);
    assert(exact);
    let live = revive_authority_matches(true, "sandbox", "sandbox", 7, 7, 7, true);
    assert(!live);
}

pub fn check_predecessor_store_refusal_rule() {
    let conflict = predecessor_store_refusal(PredecessorStoreFault::Conflict);
    let not_found = predecessor_store_refusal(PredecessorStoreFault::NotFound);
    let unverified = predecessor_store_refusal(PredecessorStoreFault::RetainedRuntimeUnverified);
    let unavailable = predecessor_store_refusal(PredecessorStoreFault::Unavailable);
    let other = predecessor_store_refusal(PredecessorStoreFault::Other);
    assert(conflict == PredecessorRefusal::CustodyLost && not_found == PredecessorRefusal::CustodyLost && unverified == PredecessorRefusal::RetainedRuntimeUnverified && unavailable == PredecessorRefusal::RetrySeconds(1) && other == PredecessorRefusal::Fatal); // checks predecessor_store_refusal_rule with worker_lifecycle::check_predecessor_store_refusal_rule in worker_lifecycle::predecessor_store_errors_keep_their_exact_refusal
}

pub fn check_predecessor_controller_rule() {
    let original = predecessor_controller_matches("original-uid", "original-uid");
    let replaced = predecessor_controller_matches("original-uid", "new-uid");
    assert(original && !replaced); // checks predecessor_controller_rule with worker_lifecycle::check_predecessor_controller_rule in worker_lifecycle::predecessor_fallback_requires_original_uid_handle_and_new_boot
}

pub fn check_predecessor_replacement_boot_rule() {
    let exact = predecessor_replacement_boot("runtime", "old", "runtime", "new", true);
    let same_boot = predecessor_replacement_boot("runtime", "old", "runtime", "old", true);
    let other = predecessor_replacement_boot("runtime", "old", "other", "new", true);
    let stopped = predecessor_replacement_boot("runtime", "old", "runtime", "new", false);
    assert(exact && !same_boot && !other && !stopped); // checks predecessor_replacement_boot_rule with worker_lifecycle::check_predecessor_replacement_boot_rule in worker_lifecycle::predecessor_fallback_requires_original_uid_handle_and_new_boot
}

pub fn check_predecessor_current_boot_rule(boot: &str) {
    let accepted = predecessor_current_boot(true, Some(boot));
    let expired = predecessor_current_boot(false, Some(boot));
    let missing = predecessor_current_boot(true, None);
    assert(accepted == Some(boot) && expired == None && missing == None); // checks predecessor_current_boot_rule with worker_lifecycle::check_predecessor_current_boot_rule in revive_predecessor::stopped_revive_predecessor_keeps_original_custody_and_provider_order
}

}

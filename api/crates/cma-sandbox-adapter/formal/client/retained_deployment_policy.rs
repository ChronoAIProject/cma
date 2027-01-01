use cma_sandbox_adapter::retained_deployment_policy::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
pub fn check_retained_request_route() {
    let first = retained_request_route(None, "4", "4", None, "stored");
    let failed = retained_request_route(Some("4"), "4", "4", Some("other"), "stored");
    assert(first == RetainedRoute::ObserveDigest && failed == RetainedRoute::Refused); // checks retained_request_route_rule with check_retained_request_route in retained_deployment_policy::retained_route_and_upgrade_keep_exact_observations
}

pub fn check_retained_upgrade_ready(home: &str)
    requires cma_runtime_wire::runtime_status::home_identity_rule(home.spec_bytes()),
{
    let ready = retained_upgrade_ready(1, 2, 1, Some(home), Some("1"), Some("1"));
    let same = retained_upgrade_ready(1, 1, 1, Some(home), Some("1"), Some("1"));
    let missing = retained_upgrade_ready(1, 2, 1, None, Some("1"), Some("1"));
    assert(ready && !same && !missing); // checks retained_upgrade_ready_rule with check_retained_upgrade_ready in retained_deployment_policy::retained_route_and_upgrade_keep_exact_observations
}

pub fn check_released_image_to_apply() {
    let missing = released_image_to_apply(None, Some("release"));
    let present = released_image_to_apply(Some("recorded"), Some("release"));
    assert(missing == Some("release") && present is None); // checks released_image_to_apply_rule with check_released_image_to_apply in retained_deployment_policy::retained_route_and_upgrade_keep_exact_observations
}

pub fn check_historical_policy_order() {
    let ordered = historical_policy_order();
    assert(ordered[0] is None && ordered[1] is Some && (ordered[1]->0)@ == "false"@ && ordered[2] is Some && (ordered[2]->0)@ == "true"@); // checks historical_policy_order_rule with check_historical_policy_order in retained_deployment_policy::retained_route_and_upgrade_keep_exact_observations
}

pub fn check_retained_journal_home() {
    let no_policy = retained_journal_home_allowed(None, None);
    let legacy = retained_journal_home_allowed(Some(false), Some((JournalHomeMode::LegacySnapshot, true)));
    let native = retained_journal_home_allowed(Some(false), Some((JournalHomeMode::NativeVctFullHomeV2, true)));
    let unowned = retained_journal_home_allowed(Some(true), Some((JournalHomeMode::NativeVctEmptyV1, false)));
    assert(no_policy && !legacy && native && !unowned); // checks retained_journal_home_rule with check_retained_journal_home in retained_deployment_policy::retained_journal_flag_requires_original_native_home
}

pub fn check_retained_policy_capability() {
    let available = retained_policy_capability(Some(7u64));
    let missing = retained_policy_capability::<u64>(None);
    assert(available == Ok(7u64) && missing == Err(())); // checks retained_policy_capability_rule with check_retained_policy_capability in retained_deployment_policy::retained_policy_requires_the_actual_provider_capability
}

pub fn check_retained_predecessor_selection() {
    use RetainedPredecessorFacts::*;
    use RetainedPredecessorPlan::*;
    let current = retained_predecessor_selection(None, "4", "4", "stored", Current(Some("stored")));
    let denied = retained_predecessor_selection(Some("4"), "4", "4", "stored", Current(Some("other")));
    let middle = retained_predecessor_selection(None, "4", "4", "stored", Historical { index: 1, digest: "other" });
    let final_match = retained_predecessor_selection(None, "4", "4", "stored", Historical { index: 2, digest: "stored" });
    let final_miss = retained_predecessor_selection(None, "4", "4", "stored", Historical { index: 2, digest: "other" });
    assert("other"@ != "stored"@) by (compute);
    assert(current == ReturnCurrent && denied == Refuse && middle == ContinueHistory && final_match == ReturnHistorical && final_miss == Refuse); // checks retained_predecessor_selection_rule with check_retained_predecessor_selection in retained_deployment_policy::retained_predecessor_keeps_current_and_first_historical_match
}

pub fn check_retained_successor_admission(home: &str)
    requires cma_runtime_wire::runtime_status::home_identity_rule(home.spec_bytes()),
{
    use RetainedSuccessorPlan::*;
    let stale = retained_successor_admission(1, 1, 1, Some(home), None, None, "original", Some("original"));
    let pending = retained_successor_admission(1, 2, 1, Some(home), None, None, "original", None);
    let foreign = retained_successor_admission(1, 2, 1, Some(home), None, None, "original", Some("foreign"));
    let exact = retained_successor_admission(1, 2, 1, Some(home), None, None, "original", Some("original"));
    assert("original"@ != "foreign"@) by (compute);
    assert(stale == RefuseGenerationOrHome && pending == ReadFingerprint && foreign == RefuseFingerprint && exact == Render); // checks retained_successor_admission_rule with check_retained_successor_admission in retained_deployment_policy::retained_successor_requires_home_generation_and_exact_fingerprint
}

pub fn check_retained_successor_fields(image: &str, identity: &str, generation: &str, contract: &str) {
    let fields = retained_successor_fields(image, identity, generation, contract);
    assert(fields.image_uri == image && fields.image_identity == identity && fields.generation == generation && fields.contract == contract); // checks retained_successor_fields_rule with check_retained_successor_fields in retained_deployment_policy::retained_successor_requires_home_generation_and_exact_fingerprint
}
}

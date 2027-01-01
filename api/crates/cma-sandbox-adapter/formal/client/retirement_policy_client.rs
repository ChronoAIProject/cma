use cma_sandbox_adapter::retirement_policy::*;
use vstd::prelude::*;

verus! {

pub fn receiver_routes_remain_distinct() {
    let receiver = RetirementReceiverFields { uid: "uid", container_id: None, restart_count: None };
    let uid = retirement_route(Some(receiver));
    let by_container = retirement_route(Some(RetirementReceiverFields { container_id: Some("container"), ..receiver }));
    let by_restart = retirement_route(Some(RetirementReceiverFields { restart_count: Some(0), ..receiver }));
    let none = retirement_route(None);
    assert(uid == RetirementRoute::Uid && by_container == RetirementRoute::Typed && by_restart == RetirementRoute::Typed && none == RetirementRoute::None); // checks retirement_route_rule with retirement_policy_client::receiver_routes_remain_distinct in retirement_policy_client::native_retirement_matches_raw_authority
}

pub fn typed_retirement_requires_all_three_original_receiver_fields() {
    proof { reveal_strlit("uid"); reveal_strlit("container"); reveal_strlit("other"); }
    let retained = RetirementReceiverFields { uid: "uid", container_id: Some("container"), restart_count: Some(2) };
    let exact = retirement_receiver_matches(retained, retained);
    let other_uid = retirement_receiver_matches(RetirementReceiverFields { uid: "other", ..retained }, retained);
    let other_container = retirement_receiver_matches(RetirementReceiverFields { container_id: None, ..retained }, retained);
    let other_restart = retirement_receiver_matches(RetirementReceiverFields { restart_count: Some(3), ..retained }, retained);
    assert(exact && !other_uid && !other_container && !other_restart); // checks retirement_receiver_matches_rule with retirement_policy_client::typed_retirement_requires_all_three_original_receiver_fields in retirement_policy_client::native_retirement_matches_raw_authority
}

pub fn retirement_checks_require_the_right_member_and_suspension_evidence() {
    let uid = retirement_checks(RetirementRoute::Uid, true, false);
    let stopped = retirement_checks(RetirementRoute::None, true, true);
    let typed_absent = retirement_checks(RetirementRoute::Typed, false, false);
    assert(uid.member_uid && uid.member_version && !uid.member_spec && !uid.absent_pods && !uid.typed_receiver && stopped.member_spec && stopped.member_version && stopped.absent_pods && !stopped.member_uid && !typed_absent.member_spec && !typed_absent.member_version && typed_absent.typed_receiver); // checks retirement_checks_rule with retirement_policy_client::retirement_checks_require_the_right_member_and_suspension_evidence in retirement_policy_client::uid_only_retirement_requires_a_version_before_either_delete
}

pub fn a_member_observation_never_counts_as_finality() {
    let present = retirement_member_absent(true);
    let absent = retirement_member_absent(false);
    assert(!present && absent); // checks retirement_member_absence_rule with retirement_policy_client::a_member_observation_never_counts_as_finality in retirement_policy_client::retirement_finality_checks_the_member_again_after_other_absences
}

pub fn legacy_cleanup_accepts_only_missing_or_exact_scope() {
    proof { reveal_strlit("scope"); reveal_strlit("other"); }
    let absent = retirement_legacy_scope_matches(None, "scope");
    let exact = retirement_legacy_scope_matches(Some("scope"), "scope");
    let foreign = retirement_legacy_scope_matches(Some("other"), "scope");
    assert(absent && exact && !foreign); // checks retirement_legacy_scope_rule with retirement_policy_client::legacy_cleanup_accepts_only_missing_or_exact_scope in retirement_policy_client::native_retirement_matches_raw_authority
}

pub fn deleting_member_cannot_supply_probe_authority() {
    let live = retirement_probe_allowed(false);
    let deleting = retirement_probe_allowed(true);
    assert(live && !deleting); // checks retirement_probe_rule with retirement_policy_client::deleting_member_cannot_supply_probe_authority in retirement_policy_client::native_retirement_matches_raw_authority
}

pub fn suspended_retirement_requires_a_recorded_version() {
    proof { reveal_strlit("0"); reveal_strlit(""); }
    let recorded = retirement_has_version(Some("0"));
    let empty = retirement_has_version(Some(""));
    let missing = retirement_has_version(None);
    assert(recorded && !empty && !missing); // checks retirement_version_rule with retirement_policy_client::suspended_retirement_requires_a_recorded_version in retirement_policy_client::native_retirement_matches_raw_authority
}

pub fn original_volume_absence_needs_native_and_absent_runtime() {
    let native_absent = retirement_volume_absence_allowed(true, false);
    let native_live = retirement_volume_absence_allowed(true, true);
    let legacy_absent = retirement_volume_absence_allowed(false, false);
    assert(native_absent && !native_live && !legacy_absent); // checks retirement_volume_absence_rule with retirement_policy_client::original_volume_absence_needs_native_and_absent_runtime in retirement_policy_client::native_retirement_matches_raw_authority
}

pub fn receipt_field_needs_the_exact_present_value() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let exact = retirement_identity_field_matches(Some("a"), "a");
    let absent = retirement_identity_field_matches(None, "a");
    let wrong = retirement_identity_field_matches(Some("b"), "a");
    assert(exact && !absent && !wrong); // checks retirement_identity_field_rule with retirement_policy_client::receipt_field_needs_the_exact_present_value in retirement_policy_client::native_retirement_matches_raw_authority
}

pub fn all_member_fields_and_both_home_fields_match_original_authority() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let expected = ("a", "a", "a", "a", "a");
    let exact = retirement_identity_fields_match(("a", Some("a"), Some("a"), Some("a"), Some("a"), Some("a")), expected);
    let name = retirement_identity_fields_match(("b", Some("a"), Some("a"), Some("a"), Some("a"), Some("a")), expected);
    let uid = retirement_identity_fields_match(("a", Some("b"), Some("a"), Some("a"), Some("a"), Some("a")), expected);
    let id = retirement_identity_fields_match(("a", Some("a"), Some("b"), Some("a"), Some("a"), Some("a")), expected);
    let generation = retirement_identity_fields_match(("a", Some("a"), Some("a"), Some("b"), Some("a"), Some("a")), expected);
    let member_home = retirement_identity_fields_match(("a", Some("a"), Some("a"), Some("a"), Some("b"), Some("a")), expected);
    let request_home = retirement_identity_fields_match(("a", Some("a"), Some("a"), Some("a"), Some("a"), Some("b")), expected);
    assert(exact && !name && !uid && !id && !generation && !member_home && !request_home); // checks retirement_identity_fields_rule with retirement_policy_client::all_member_fields_and_both_home_fields_match_original_authority in retirement_policy_client::native_retirement_matches_raw_authority
}

pub fn socket_token_is_exact_and_distinguishes_open_from_unavailable() {
    let open: &[u8] = &[b'0', b'\n'];
    let unavailable: &[u8] = &[b'1', b'\n'];
    let suffix: &[u8] = &[b'1', b'\n', b'x'];
    let foreign: &[u8] = &[b'1', b'x'];
    let wrong: &[u8] = &[b'2', b'\n'];
    proof {
        assert(open@ =~= seq![b'0', b'\n']);
        assert(unavailable@ =~= seq![b'1', b'\n']);
        assert(suffix@ =~= seq![b'1', b'\n', b'x']);
        assert(foreign@ =~= seq![b'1', b'x']);
        assert(wrong@ =~= seq![b'2', b'\n']);
    }
    let a = retirement_socket_result(open);
    let b = retirement_socket_result(unavailable);
    let c = retirement_socket_result(suffix);
    let d = retirement_socket_result(foreign);
    let e = retirement_socket_result(wrong);
    assert(a == Some(false) && b == Some(true) && c == None && d == None && e == None); // checks retirement_socket_rule with retirement_policy_client::socket_token_is_exact_and_distinguishes_open_from_unavailable in retirement_policy_client::native_retirement_matches_raw_authority
}

pub fn hosted_retirement_probe_requires_the_exact_observed_receiver() {
    proof { reveal_strlit("pod"); reveal_strlit("other"); reveal_strlit("proc"); }
    let original = RetirementReceiverFields { uid: "pod", container_id: None, restart_count: None };
    let different = RetirementReceiverFields { uid: "other", ..original };
    let changed_container = RetirementReceiverFields { container_id: Some("proc"), ..original };
    let changed_restart = RetirementReceiverFields { restart_count: Some(0), ..original };
    let unavailable = hosted_retirement_probe_result(Some((original, true)), original);
    let reachable = hosted_retirement_probe_result(Some((original, false)), original);
    let foreign = hosted_retirement_probe_result(Some((different, true)), original);
    let replacement = hosted_retirement_probe_result(Some((changed_container, true)), original);
    let restarted = hosted_retirement_probe_result(Some((changed_restart, true)), original);
    let unknown = hosted_retirement_probe_result(None, original);
    assert(unavailable == Some(true) && reachable == Some(false) && foreign.is_none() && replacement.is_none() && restarted.is_none() && unknown.is_none()); // checks hosted_retirement_probe_rule with retirement_policy_client::hosted_retirement_probe_requires_the_exact_observed_receiver in retirement_policy_client::hosted_retirement_probe_keeps_the_original_receiver
}

}

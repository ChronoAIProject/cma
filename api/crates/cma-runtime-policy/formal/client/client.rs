use cma_runtime_policy::{
    proofs::{
        failure_tag, scope_tag, accepts_switch_entry, active_switch, add_age, allows_captured_outbound, allows_outbound, can_project,
        canonical_digits, compare_installation, compare_key_names, compatible_version,
        complete_keys, effective_age, failure_applies, failure_wire_name, in_scope, installation, is_stale, key_less,
        matching_digest, next_revision, outbound_allowed, plan_installation_update,
        projection_millis, projection_observation, projection_scope, projection_source, projection_target, retry_override,
        retry_value, revision_number, revision_number_value, revision_successor, revision_text, revision_valid,
        scope_includes, scope_wire_name, should_mark_stale, stale_at, switch_active, valid_key_set,
        version_supported, wire_age, InstallationSnapshot, InstallationUpdate, Observation, RevisionRefusal,
        same_installation_values, INSTALLATION_SWITCH_COUNT,
    },
    FailurePolicy, InstallResult, Revision, Scope,
};
use vstd::prelude::*;

verus! {

pub fn check_effective_age() {
    let capped = add_age(18_446_744_073_709_551_615_999_999_998, 2);
    assert(capped == 18_446_744_073_709_551_615_999_999_999); // checks effective_age as age with check_effective_age in authority_age_saturates_and_elapsed_time_does_not_go_backwards
    let exact = add_age(18_446_744_073_709_551_615_999_999_998, 1);
    let below = add_age(18_446_744_073_709_551_615_999_999_998, 0);
    let short = add_age(29_999_999_999, 1);
    let excessive = add_age(u128::MAX, u128::MAX);
    assert(exact == 18_446_744_073_709_551_615_999_999_999);
    assert(below == 18_446_744_073_709_551_615_999_999_998);
    assert(short == 30_000_000_000);
    assert(excessive == 18_446_744_073_709_551_615_999_999_999);
}

proof fn age_boundaries() {
    assert(effective_age(0, 0, 0));
    assert(effective_age(18_446_744_073_709_551_615_999_999_998, 0, 18_446_744_073_709_551_615_999_999_998));
    assert(effective_age(18_446_744_073_709_551_615_999_999_998, 1, 18_446_744_073_709_551_615_999_999_999));
    assert(effective_age(18_446_744_073_709_551_615_999_999_998, 2, 18_446_744_073_709_551_615_999_999_999));
    assert(!effective_age(18_446_744_073_709_551_615_999_999_998, 1, 18_446_744_073_709_551_615_999_999_998));
    assert(!effective_age(18_446_744_073_709_551_615_999_999_998, 2, 18_446_744_073_709_551_615_999_999_998));
    assert(effective_age(u128::MAX, u128::MAX, 18_446_744_073_709_551_615_999_999_999));
}

pub fn check_stale() {
    let on_time = is_stale(false, 30_000_000_000);
    assert(!on_time); // checks stale_at as stale with check_stale in expiry_and_outbound_cutoff_use_the_exact_thirty_second_boundary
    let late = is_stale(false, 30_000_000_001);
    let marked = is_stale(true, 0);
    assert(late && marked);
}

proof fn stale_boundaries() {
    assert(stale_at(false, 29_999_999_999, false));
    assert(stale_at(false, 30_000_000_000, false));
    assert(stale_at(false, 30_000_000_001, true));
    assert(!stale_at(false, 30_000_000_000, true));
    assert(!stale_at(false, 30_000_000_001, false));
    assert(stale_at(true, 0, true));
    assert(!stale_at(true, 0, false));
}

pub fn check_outbound() {
    let on_time = allows_outbound(Some(true), false, Some(30_000_000_000));
    assert(on_time); // checks outbound_allowed as outbound with check_outbound in expiry_and_outbound_cutoff_use_the_exact_thirty_second_boundary
    let late = allows_outbound(Some(true), false, Some(30_000_000_001));
    let cold = allows_outbound(Some(true), false, None);
    let configured = allows_outbound(Some(true), true, None);
    let disabled = allows_outbound(Some(false), true, None);
    let missing = allows_outbound(None, true, None);
    assert(!late && !cold && configured && !disabled && !missing);
}

proof fn outbound_boundaries() {
    assert(outbound_allowed(Some(true), false, Some(30_000_000_000), true));
    assert(!outbound_allowed(Some(true), false, Some(30_000_000_000), false));
    assert(outbound_allowed(Some(true), false, Some(30_000_000_001), false));
    assert(!outbound_allowed(Some(true), false, Some(30_000_000_001), true));
    assert(outbound_allowed(Some(true), true, Some(30_000_000_001), true));
    assert(!outbound_allowed(Some(false), false, Some(0), true));
    assert(!outbound_allowed(None, false, Some(0), true));
}

pub fn check_failure() {
    let tied = should_mark_stale(false, Some(0));
    assert(tied); // checks failure_applies as failure with check_failure in read_failure_compares_the_authority_timestamp_and_includes_equality
    let newer = should_mark_stale(false, Some(1));
    let older = should_mark_stale(false, Some(-1));
    let unconditional = should_mark_stale(false, None);
    let already_stale = should_mark_stale(true, None);
    assert(!newer && older && unconditional && !already_stale);
}

proof fn failure_boundaries() {
    assert(failure_applies(false, Some(-1i8), true));
    assert(!failure_applies(false, Some(-1i8), false));
    assert(failure_applies(false, Some(0i8), true));
    assert(!failure_applies(false, Some(0i8), false));
    assert(failure_applies(false, Some(1i8), false));
    assert(!failure_applies(false, Some(1i8), true));
    assert(failure_applies(false, Some(i8::MIN), true));
    assert(failure_applies(false, Some(i8::MAX), false));
    assert(failure_applies(false, None, true));
    assert(!failure_applies(true, Some(0i8), true));
}

pub fn check_installation_values() {
    let retained = [Some(false)];
    let changed = [Some(true)];
    let missing = [None];
    let equal = same_installation_values(&retained, &retained);
    let other = same_installation_values(&retained, &changed);
    let absent = same_installation_values(&retained, &missing);
    assert(equal && !other && !absent); // checks installation_values with check_installation_values in installation_refusals_keep_their_order_and_leave_the_authority_intact
}

pub fn check_installation() {
    let retained_value = [Some(false); INSTALLATION_SWITCH_COUNT];
    let different_value = [Some(true); INSTALLATION_SWITCH_COUNT];
    let installed = InstallationSnapshot {
        epoch: 22, revision: 2, document_schema_version: 1, registry_version: 1,
        defaults_hash: "defaults", scope: Scope::EventGateway, values: retained_value, digest: "same-digest",
    };
    let wrong_epoch = InstallationSnapshot { epoch: 23, revision: 1, ..installed };
    let old = InstallationSnapshot { revision: 1, ..installed };
    let new = InstallationSnapshot { revision: 3, ..installed };
    let different = InstallationSnapshot { values: different_value, ..installed };
    proof {
        assert(INSTALLATION_SWITCH_COUNT == 13);
        assert(installed.values@[0] == Some(false));
        assert(different.values@[0] == Some(true));
        assert(!(installed.values@ =~= different.values@));
    }
    let wrong = compare_installation(&installed, &wrong_epoch, 1, 0,
        Observation { age: 30, stale: false }, Observation { age: 29, stale: true });
    let older = compare_installation(&installed, &old, 1, 0,
        Observation { age: 30, stale: false }, Observation { age: 29, stale: true });
    let conflict = compare_installation(&installed, &different, 1, 0,
        Observation { age: 30, stale: false }, Observation { age: 29, stale: true });
    let ghost exact_refusals = wrong == Err(RevisionRefusal::EpochMismatch)
        && older == Err(RevisionRefusal::OlderRevision)
        && conflict == Err(RevisionRefusal::RevisionMismatch);
    assert(exact_refusals); // checks installation as installation with check_installation in installation_refusals_keep_their_order_and_leave_the_authority_intact

    let prior = compare_installation(&installed, &installed, 1, 0,
        Observation { age: 30, stale: false }, Observation { age: 29, stale: true });
    let advanced = compare_installation(&installed, &new, 1, 0,
        Observation { age: 30, stale: false }, Observation { age: 31, stale: true });
    let refreshed = compare_installation(&installed, &installed, 0, 0,
        Observation { age: 30, stale: true }, Observation { age: 29, stale: false });
    let marked = compare_installation(&installed, &installed, 0, 0,
        Observation { age: 30, stale: false }, Observation { age: 30, stale: true });
    let aged = compare_installation(&installed, &installed, 0, 0,
        Observation { age: 30, stale: true }, Observation { age: 31, stale: false });
    let tied = compare_installation(&installed, &installed, 0, 0,
        Observation { age: 30, stale: true }, Observation { age: 30, stale: false });
    assert(prior == Ok(InstallResult::Unchanged));
    assert(advanced == Ok(InstallResult::Installed));
    assert(refreshed == Ok(InstallResult::Refreshed));
    assert(marked == Ok(InstallResult::MarkedStale));
    assert(aged == Ok(InstallResult::Unchanged));
    assert(tied == Ok(InstallResult::Unchanged));
}

pub fn check_younger_stale_observation(snapshot: &InstallationSnapshot) {
    let result = compare_installation(snapshot, snapshot, 0, 0,
        Observation { age: 30, stale: false }, Observation { age: 29, stale: true });
    assert(result == Ok(InstallResult::Refreshed)); // checks installation as younger-stale with check_younger_stale_observation in a_younger_stale_observation_replaces_fresh_authority_age definition of rules::compare_installation
}

proof fn refresh_boundaries(snapshot: &InstallationSnapshot) {
    let stale = Observation { age: 30, stale: true };
    let fresh = Observation { age: 30, stale: false };
    let younger = Observation { age: 29, stale: false };
    assert(installation(snapshot, snapshot, 0, 0, stale, younger, Ok(InstallResult::Refreshed)));
    assert(installation(snapshot, snapshot, 0, 0, stale, fresh, Ok(InstallResult::Unchanged)));
    assert(!installation(snapshot, snapshot, 0, 0, stale, fresh, Ok(InstallResult::Refreshed)));
}

proof fn younger_stale_boundaries(snapshot: &InstallationSnapshot) {
    let current = Observation { age: 30, stale: false };
    let younger_stale = Observation { age: 29, stale: true };
    let tied_stale = Observation { age: 30, stale: true };
    assert(installation(snapshot, snapshot, 0, 0, current, younger_stale, Ok(InstallResult::Refreshed)));
    assert(!installation(snapshot, snapshot, 0, 0, current, younger_stale, Ok(InstallResult::MarkedStale)));
    assert(installation(snapshot, snapshot, 0, 0, current, tied_stale, Ok(InstallResult::MarkedStale)));
    assert(!installation(snapshot, snapshot, 0, 0, current, tied_stale, Ok(InstallResult::Refreshed)));
}

pub fn check_revision_number() {
    let answer = revision_number(0);
    assert(answer); // checks revision_valid as revision-number with check_revision_number in revision_limits_and_canonical_decimal
    let other = revision_number(-1);
    assert(!other);
}

proof fn revision_number_boundaries() {
    assert(revision_valid(0, true));
    assert(!revision_valid(0, false));
    assert(revision_valid(-1i64, false));
}

pub fn check_next_revision() {
    let answer = next_revision(i64::MAX);
    assert(answer == None); // checks revision_successor as next-revision with check_next_revision in revision_limits_and_canonical_decimal
    let other = next_revision(0);
    assert(other == Some(1i64));
}

proof fn next_revision_boundaries() {
    assert(revision_successor(i64::MAX, None));
    assert(!revision_successor(i64::MAX, Some(0i64)));
    assert(revision_successor(0, Some(1i64)));
}

pub fn check_revision_text() {
    let single_zero: &[u8] = &[b'0'];
    let single_nine: &[u8] = &[b'9'];
    let padded: &[u8] = &[b'0', b'8'];
    let signed: &[u8] = &[b'+', b'0'];
    let zero = revision_text(single_zero);
    let nine = revision_text(single_nine);
    let leading_zero = revision_text(padded);
    let explicit_sign = revision_text(signed);
    proof {
        assert(single_zero@ =~= seq![48u8]);
        assert(single_nine@ =~= seq![57u8]);
        assert(padded@ =~= seq![48u8, 56]);
        assert(signed@ =~= seq![43u8, 48]);
        assert(canonical_digits(seq![48u8], Some(0i64))) by (compute);
        assert(canonical_digits(seq![57u8], Some(9i64))) by (compute);
        assert(canonical_digits(seq![48u8, 56], None)) by (compute);
        assert(canonical_digits(seq![43u8, 48], None)) by (compute);
    }
    let ghost exact = zero == Some(0i64) && nine == Some(9i64) && leading_zero.is_none() && explicit_sign.is_none();
    assert(exact); // checks canonical_digits as revision-text with check_revision_text in revision_limits_and_canonical_decimal
}

proof fn revision_text_boundaries() {
    assert(canonical_digits(seq![48u8], Some(0i64))) by (compute);
    assert(!canonical_digits(seq![48u8], Some(1i64))) by (compute);
    assert(canonical_digits(seq![48u8, 56], None)) by (compute);
}

pub fn check_compatible_version() {
    let answer = compatible_version(false, 1, 1, false, true);
    assert(answer); // checks version_supported as compatible-version with check_compatible_version in projection_validation_preserves_error_order_and_identity
    let other = compatible_version(true, 1, 1, true, false);
    assert(!other);
}

proof fn compatible_version_boundaries() {
    assert(version_supported(false, 1, 1, false, true, true));
    assert(!version_supported(false, 1, 1, false, true, false));
    assert(version_supported(true, 1, 1, true, false, false));
}

pub fn check_scope_includes() {
    let answer = scope_includes(0, 1);
    assert(answer); // checks in_scope as scope-includes with check_scope_includes in registry_membership_and_retired_visibility
    let foreign = scope_includes(1, 0);
    let local = scope_includes(1, 1);
    let authority = scope_includes(0, 0);
    assert(!foreign && local && authority);
}

proof fn scope_includes_boundaries() {
    assert(in_scope(0, 1, true));
    assert(!in_scope(0, 1, false));
    assert(in_scope(1, 0, false));
    assert(in_scope(1, 1, true));
    assert(in_scope(0, 0, true));
}

pub fn check_active_switch() {
    let answer = active_switch(12);
    assert(!answer); // checks switch_active as active-switch with check_active_switch in registry_membership_and_retired_visibility
    let other = active_switch(11);
    assert(other);
}

proof fn active_switch_boundaries() {
    assert(switch_active(12, false));
    assert(!switch_active(12, true));
    assert(switch_active(11, true));
}

pub fn check_projection_source() {
    let authority = projection_source(0);
    assert(authority); // checks can_project as projection-source with check_projection_source in projection_age_rounds_up_and_saturates
    let consumer = projection_source(1);
    assert(!consumer);
}

proof fn projection_source_boundaries() {
    assert(can_project(0, true));
    assert(!can_project(0, false));
    assert(can_project(1, false));
    assert(!can_project(1, true));
}

pub fn check_projection_millis() {
    let answer = projection_millis(1);
    assert(answer == 1); // checks wire_age as projection-millis with check_projection_millis in projection_age_rounds_up_and_saturates
    let exact = projection_millis(1_000_000);
    let above = projection_millis(1_000_001);
    let capped = projection_millis(u128::MAX);
    assert(exact == 1);
    assert(above == 2);
    assert(capped == u64::MAX);
}

proof fn projection_millis_boundaries() {
    assert(wire_age(0, 0));
    assert(wire_age(1, 1));
    assert(!wire_age(1, 0));
    assert(wire_age(1_000_000, 1));
    assert(wire_age(1_000_001, 2));
    assert(wire_age(18_446_744_073_709_551_615_000_000, u64::MAX));
    assert(wire_age(18_446_744_073_709_551_615_000_001, u64::MAX));
}

pub fn check_projection_scope() {
    let answer = projection_scope(0);
    assert(!answer); // checks projection_target as projection-scope with check_projection_scope in projection_validation_preserves_error_order_and_identity
    let other = projection_scope(1);
    assert(other);
}

proof fn projection_scope_boundaries() {
    assert(projection_target(0, false));
    assert(!projection_target(0, true));
    assert(projection_target(1, true));
}

pub fn check_valid_key_set() {
    let answer = valid_key_set(true, false, true);
    assert(!answer); // checks complete_keys as valid-key-set with check_valid_key_set in registry_membership_and_retired_visibility
    let other = valid_key_set(false, false, true);
    assert(other);
}

proof fn valid_key_set_boundaries() {
    assert(complete_keys(true, false, true, false));
    assert(!complete_keys(true, false, true, true));
    assert(complete_keys(false, false, true, true));
}

pub fn check_retry_override() {
    let answer = retry_override(true, None);
    assert(answer == Some(false)); // checks retry_value as retry-override with check_retry_override in registry_membership_and_retired_visibility
    let other = retry_override(false, None);
    assert(other == None);
}

proof fn retry_override_boundaries() {
    assert(retry_value(true, None, Some(false)));
    assert(!retry_value(true, None, None));
    assert(retry_value(false, None, None));
}

pub fn check_new_key() {
    let absent = accepts_switch_entry(None);
    let disabled = accepts_switch_entry(Some(false));
    let enabled = accepts_switch_entry(Some(true));
    assert(absent && !disabled && !enabled); // checks new_key as new-key with check_new_key in registry_membership_and_retired_visibility
}

pub fn check_matching_digest() {
    let matching = matching_digest("abc", "abc");
    let different = matching_digest("abc", "abd");
    proof {
        reveal_strlit("abc"); reveal_strlit("abd");
    }
    assert(matching && !different); // checks digest_matches as digest with check_matching_digest in projection_validation_preserves_error_order_and_identity
}

pub fn check_key_order() {
    use std::cmp::Ordering;
    let before: &[u8] = &[b'C', b'H'];
    let after: &[u8] = &[b'C', b'M'];
    let prefix: &[u8] = &[b'C'];
    let first = compare_key_names(before, after);
    let second = compare_key_names(after, before);
    let short = compare_key_names(prefix, before);
    let equal = compare_key_names(before, before);
    proof {
        assert(!key_less(after@, before@)) by {
            assert forall |i: int| 0 <= i < after@.len() && i < before@.len()
                implies after@[i] >= before@[i] by { }
        }
        assert(!key_less(before@, prefix@)) by {
            assert forall |i: int| 0 <= i < before@.len() && i < prefix@.len()
                implies before@[i] >= prefix@[i] by { }
        }
        assert(!key_less(before@, before@));
    }
    let ghost matches_order = first == Ordering::Less && second == Ordering::Greater
        && short == Ordering::Less && equal == Ordering::Equal;
    assert(matches_order); // checks key_order as key-order with check_key_order in registry_membership_and_retired_visibility
}

pub fn check_installation_update() {
    let installed = plan_installation_update(InstallResult::Installed, 7u8, 11u16, 13u16, true);
    let refreshed = plan_installation_update(InstallResult::Refreshed, 17u8, 23u16, 29u16, false);
    let marked = plan_installation_update(InstallResult::MarkedStale, 0u8, 0u16, 0u16, false);
    let unchanged = plan_installation_update(InstallResult::Unchanged, 0u8, 0u16, 0u16, false);
    let ghost exact = installed == InstallationUpdate::Replace { snapshot: 7u8, observed_at: 11u16, source_age: 13u16, stale: true }
        && refreshed == InstallationUpdate::Replace { snapshot: 17u8, observed_at: 23u16, source_age: 29u16, stale: false }
        && marked is MarkStale && unchanged is Keep;
    assert(exact); // checks installation_update as install-update with check_installation_update in same_revision_refresh_requires_a_nonregressing_observation_and_strictly_newer_age
}

pub fn check_scope_wire_tag() {
    let manager = scope_wire_name(0);
    let gateway = scope_wire_name(1);
    assert(manager@ == "agent_manager"@ && gateway@ == "event_gateway"@); // checks scope_wire_tag as scope-wire-tag with check_scope_wire_tag in snapshot_digests_preserve_registry_scope_and_retained_values
}

pub fn check_projection_observation() {
    let young = projection_observation(29_999, 1_000_001, true);
    let saturated = projection_observation(u64::MAX, u128::MAX, false);
    assert(young.age == 30_000_000_001 && young.stale && saturated.age == 18_446_744_073_709_551_615_999_999_999 && !saturated.stale); // checks projection_observation_rule as projection-observation with check_projection_observation in authority_age_saturates_and_elapsed_time_does_not_go_backwards
}

pub fn check_captured_outbound() {
    let enabled = |index: usize| -> (value: Option<bool>)
        ensures value == Some(index == 11),
    { Some(index == 11) };
    let other_enabled = |index: usize| -> (value: Option<bool>)
        ensures value == Some(index == 10),
    { Some(index == 10) };
    let permitted = allows_captured_outbound(enabled, false, Some(30_000_000_000));
    let refused = allows_captured_outbound(other_enabled, true, None);
    assert(permitted && !refused); // checks captured_outbound_rule as captured-outbound with check_captured_outbound in expiry_and_outbound_cutoff_use_the_exact_thirty_second_boundary
}

pub fn check_construct_revision() {
    let refused = Revision::new(-1);
    let admitted = Revision::new(37);
    let ghost exact = admitted is Some && revision_number_value(admitted->Some_0) == 37;
    assert(exact && refused is None); // checks construct_revision as construct-revision with check_construct_revision in revision_limits_and_canonical_decimal
}

pub fn check_advance_revision() {
    let revision = Revision::new(37).unwrap();
    let next = revision.next();
    let max = Revision::new(i64::MAX).unwrap();
    let absent = max.next();
    let ghost exact = next is Some && revision_number_value(next->Some_0) == 38;
    assert(exact && absent is None); // checks advance_revision as advance-revision with check_advance_revision in revision_limits_and_canonical_decimal
}

pub fn check_failure_wire_tag() {
    let hold = failure_wire_name(0);
    let deny = failure_wire_name(1);
    assert(hold@ == "hold_last_valid"@ && deny@ == "deny_new_when_stale"@); // checks failure_wire_tag as failure-wire-tag with check_failure_wire_tag in snapshot_digests_preserve_registry_scope_and_retained_values
}


pub fn check_typed_scope() {
    let manager = scope_tag(Scope::AgentManager);
    let gateway = scope_tag(Scope::EventGateway);
    assert(manager@ == "agent_manager"@ && gateway@ == "event_gateway"@); // checks typed_scope_tag as typed-scope with check_typed_scope in snapshot_digests_preserve_registry_scope_and_retained_values
}

pub fn check_typed_failure() {
    let hold = failure_tag(FailurePolicy::HoldLastValid);
    let deny = failure_tag(FailurePolicy::DenyNewWhenStale);
    assert(hold@ == "hold_last_valid"@ && deny@ == "deny_new_when_stale"@); // checks typed_failure_tag as typed-failure with check_typed_failure in snapshot_digests_preserve_registry_scope_and_retained_values
}

}

use cma_runtime_policy::{proofs as checked, RuntimeSwitchKey};
use vstd::string::StringSliceAdditionalSpecFns;


verus! {

pub fn check_catalog_row() {
    let row = RuntimeSwitchKey::OutboundMessages.spec();
    assert(row.name@ == "CMAEG_OUTBOUND_MESSAGES_WRITES_ENABLED"@ && row.owner is EventGateway && row.default && row.failure is DenyNewWhenStale); // checks catalog_row as catalog-row with check_catalog_row in registry_wire_names_match_the_catalog
}

pub fn check_scope_includes_key() {
    let retained = Scope::EventGateway.includes(RuntimeSwitchKey::RetiredContextRetry);
    let manager = Scope::EventGateway.includes(RuntimeSwitchKey::ManagerContextDiagnostics);
    assert(retained && !manager); // checks scope_includes_key as scope-includes-key with check_scope_includes_key in registry_membership_and_retired_visibility
}

pub fn check_active_key() {
    let retained = RuntimeSwitchKey::RetiredContextRetry.active();
    assert(!retained); // checks active_key as active-key with check_active_key in registry_membership_and_retired_visibility
}

pub fn check_catalog_order(left: RuntimeSwitchKey, right: RuntimeSwitchKey) {
    let result = checked::compare_keys(left, right);
    assert(checked::key_order(checked::key_name(left).spec_bytes(), checked::key_name(right).spec_bytes(), result)); // checks catalog_order as catalog-order with check_catalog_order in registry_wire_names_match_the_catalog
}

pub fn check_duration_parts() {
    let parts = checked::duration_parts(30_000_000_001);
    assert(parts == (30u64, 1u32)); // checks exact_duration_parts as exact-duration-parts with check_duration_parts in authority_age_saturates_and_elapsed_time_does_not_go_backwards
}

pub fn check_registry_record(sink: &mut checked::ByteSink) {
    let ghost before = checked::written(sink);
    checked::write_registry_record(sink, RuntimeSwitchKey::OutboundMessages);
    assert(checked::written(sink) =~= before + "CMAEG_OUTBOUND_MESSAGES_WRITES_ENABLED".spec_bytes() + seq![9u8] + "event_gateway".spec_bytes() + seq![9u8] + b"true"@ + seq![9u8] + "deny_new_when_stale".spec_bytes() + seq![10u8]); // checks registry_record_appended as registry-record with check_registry_record in snapshot_digests_preserve_registry_scope_and_retained_values
}

pub fn check_registry_stream(sink: &mut checked::ByteSink) {
    let ghost start = checked::written(sink).len() as int;
    checked::write_registry(sink);
    assert(checked::written(sink).subrange(start, start + 31) =~= b"cma-runtime-switch-registry-v1\n"@); // checks registry_stream as registry-stream with check_registry_stream in snapshot_digests_preserve_registry_scope_and_retained_values
}

pub fn check_projection_record(sink: &mut checked::ByteSink) {
    let ghost before = checked::written(sink);
    checked::write_projection_record(sink, (RuntimeSwitchKey::RetiredContextRetry, true));
    assert(checked::written(sink) =~= before + "CMAEG_CONTEXT_RETRY_ENABLED".spec_bytes() + seq![1u8]); // checks projection_record_appended as projection-record with check_projection_record in snapshot_digests_preserve_registry_scope_and_retained_values
}

pub fn check_projection_stream(sink: &mut checked::ByteSink) {
    let ghost before = checked::written(sink);
    checked::write_projection(sink, Scope::EventGateway, "defaults", &[]);
    assert(checked::written(sink) =~= before + b"cma-runtime-switch-projection-v1\n"@ + "event_gateway".spec_bytes() + "defaults".spec_bytes()); // checks projection_stream as projection-stream with check_projection_stream in snapshot_digests_preserve_registry_scope_and_retained_values
}

pub fn check_digest_view(digest: &String) {
    let result = checked::digest_view(digest);
    assert(result@ == digest@); // checks digest_view_rule as digest-view with check_digest_view in snapshot_digests_preserve_registry_scope_and_retained_values
}

pub fn check_append_bytes(sink: &mut checked::ByteSink, input: &[u8]) {
    let ghost before = checked::written(sink);
    sink.append(input);
    assert(checked::written(sink) =~= before + input@); // checks appended as append-bytes with check_append_bytes in snapshot_digests_preserve_registry_scope_and_retained_values
}

}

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


pub fn check_captured_values_are_the_original_payloads() {
    use cma_runtime_policy::proofs::{Captured, captured_values};
    let values: Captured<u64, u64> = Captured::Values(8);
    let loaded: Captured<u64, u64> = Captured::Loaded(9);
    let a = captured_values(&values);
    let b = captured_values(&loaded);
    assert((a matches Some(original) && *original == 8) && b.is_none()); // checks captured_values_rule as captured-values with check_captured_values_are_the_original_payloads in installation_refusals_keep_their_order_and_leave_the_authority_intact
}

pub fn check_versions_only_come_from_installed_captures() {
    use cma_runtime_policy::proofs::{Captured, captured_version};
    let values: Captured<u64, u64> = Captured::Values(8);
    let loaded: Captured<u64, u64> = Captured::Loaded(9);
    let a = captured_version(&values);
    let b = captured_version(&loaded);
    assert(a.is_none() && (b matches Some(original) && *original == 9)); // checks captured_version_rule as captured-version with check_versions_only_come_from_installed_captures in installation_refusals_keep_their_order_and_leave_the_authority_intact
}

pub fn check_retired_key_never_reaches_capture_lookup() {
    use cma_runtime_policy::{RuntimeSwitchKey, proofs::live_lookup};
    let current = live_lookup(RuntimeSwitchKey::OutboundMessages);
    let retired = live_lookup(RuntimeSwitchKey::RetiredContextRetry);
    assert(current == Some(RuntimeSwitchKey::OutboundMessages) && retired.is_none()); // checks live_lookup_rule as live-lookup with check_retired_key_never_reaches_capture_lookup in registry_membership_and_retired_visibility
}

pub fn check_only_the_cell_scope_can_install() {
    use cma_runtime_policy::proofs::scoped_installation;
    let same = scoped_installation(Scope::AgentManager, Scope::AgentManager);
    let mismatch = scoped_installation(Scope::AgentManager, Scope::EventGateway);
    assert(same && !mismatch); // checks scoped_installation_rule as scoped-installation with check_only_the_cell_scope_can_install in installation_refusals_keep_their_order_and_leave_the_authority_intact
}

pub fn check_only_platform_state_can_install() {
    use cma_runtime_policy::proofs::{InstallationTarget, PolicyState, installation_target};
    let environment: PolicyState<u64, u64> = PolicyState::Environment(7);
    let cold: PolicyState<u64, u64> = PolicyState::Platform(None);
    let loaded: PolicyState<u64, u64> = PolicyState::Platform(Some(8));
    let a = installation_target(&environment);
    let b = installation_target(&cold);
    let c = installation_target(&loaded);
    assert(a is Environment && (b matches InstallationTarget::First(install) && install is Installed) && (c matches InstallationTarget::Compare(saved) && *saved == 8)); // checks installation_target_rule as installation-target with check_only_platform_state_can_install in installation_refusals_keep_their_order_and_leave_the_authority_intact
}

pub fn check_failure_alters_only_a_loaded_policy() {
    use cma_runtime_policy::proofs::{PolicyState, failure_target};
    let environment: PolicyState<u64, u64> = PolicyState::Environment(7);
    let cold: PolicyState<u64, u64> = PolicyState::Platform(None);
    let loaded: PolicyState<u64, u64> = PolicyState::Platform(Some(8));
    let a = failure_target(&environment);
    let b = failure_target(&cold);
    let c = failure_target(&loaded);
    assert(a.is_none() && b.is_none() && (c matches Some(saved) && *saved == 8)); // checks failure_target_rule as failure-target with check_failure_alters_only_a_loaded_policy in read_failure_compares_the_authority_timestamp_and_includes_equality
}

pub fn check_projection_requires_loaded_authority() {
    use cma_runtime_policy::proofs::{PolicyState, projection_capture};
    let environment: PolicyState<u64, u64> = PolicyState::Environment(7);
    let cold: PolicyState<u64, u64> = PolicyState::Platform(None);
    let loaded: PolicyState<u64, u64> = PolicyState::Platform(Some(8));
    let a = projection_capture(&environment, Scope::AgentManager);
    let b = projection_capture(&cold, Scope::AgentManager);
    let c = projection_capture(&loaded, Scope::EventGateway);
    let d = projection_capture(&loaded, Scope::AgentManager);
    assert(a.is_none() && b.is_none() && c.is_none() && (d matches Some(original) && *original == 8)); // checks projection_capture_rule as projection-capture with check_projection_requires_loaded_authority in projection_age_rounds_up_and_saturates
}

pub fn check_operation_capture_preserves_each_authority() {
    use cma_runtime_policy::proofs::{OperationCapture, PolicyState, operation_capture};
    let environment: PolicyState<u64, u64> = PolicyState::Environment(7);
    let cold: PolicyState<u64, u64> = PolicyState::Platform(None);
    let loaded: PolicyState<u64, u64> = PolicyState::Platform(Some(8));
    let a = operation_capture(&environment);
    let b = operation_capture(&cold);
    let c = operation_capture(&loaded);
    assert((a matches OperationCapture::Environment(values) && *values == 7) && b is Cold && (c matches OperationCapture::Loaded(loaded) && *loaded == 8)); // checks operation_capture_rule as authority-capture with check_operation_capture_preserves_each_authority in expiry_and_outbound_cutoff_use_the_exact_thirty_second_boundary
}

pub fn check_header_refuses_nil_and_unknown_versions() {
    use cma_runtime_policy::proofs::live_version;
    let accepted = live_version(1, 1, 1);
    let nil = live_version(0, 1, 1);
    let schema = live_version(1, 2, 1);
    let registry = live_version(1, 1, 2);
    assert(accepted && !nil && !schema && !registry); // checks live_version_rule as live-version with check_header_refuses_nil_and_unknown_versions in projection_validation_preserves_error_order_and_identity
}

pub fn check_version_defaults_require_identical_observed_digest(a: &str, b: &str)
    requires a@ != b@,
        b@ != "e3e79156e34322e63373d6640440660acaf3983ee4d2af673582d6052c35b5b0"@,
{
    use cma_runtime_policy::proofs::version_defaults;
    let current = version_defaults(a, a);
    let incompatible = version_defaults(b, a);
    let retained = version_defaults("e3e79156e34322e63373d6640440660acaf3983ee4d2af673582d6052c35b5b0", a);
    assert(current && !incompatible && retained); // checks version_defaults_rule as version-defaults with check_version_defaults_require_identical_observed_digest in snapshot_digests_preserve_registry_scope_and_retained_values
}

pub fn check_only_one_defaults_digest_enables_retained_compatibility() {
    use cma_runtime_policy::proofs::retired_defaults;
    proof! { reveal_strlit(""); reveal_strlit("e3e79156e34322e63373d6640440660acaf3983ee4d2af673582d6052c35b5b0"); }
    let accepted = retired_defaults("e3e79156e34322e63373d6640440660acaf3983ee4d2af673582d6052c35b5b0");
    let refused = retired_defaults("");
    assert(accepted && !refused); // checks retired_defaults_rule as retired-defaults with check_only_one_defaults_digest_enables_retained_compatibility in snapshot_digests_preserve_registry_scope_and_retained_values
}

pub fn check_outbound_reads_only_the_outbound_switch() {
    use cma_runtime_policy::{RuntimeSwitchKey, proofs::outbound_key};
    let accepted = outbound_key(11);
    let other = outbound_key(10);
    let retained = outbound_key(12);
    assert(accepted == Some(RuntimeSwitchKey::OutboundMessages) && other.is_none() && retained.is_none()); // checks outbound_key_rule as outbound-key with check_outbound_reads_only_the_outbound_switch in expiry_and_outbound_cutoff_use_the_exact_thirty_second_boundary
}

pub fn check_environment_mode_never_includes_platform() {
    use cma_runtime_policy::{SourceMode, proofs::environment_source};
    let environment = environment_source(SourceMode::Environment);
    let platform = environment_source(SourceMode::Platform);
    assert(environment && !platform); // checks environment_source_rule as environment-source with check_environment_mode_never_includes_platform in expiry_and_outbound_cutoff_use_the_exact_thirty_second_boundary
}

pub fn check_source_wire_preserves_each_variant() {
    use cma_runtime_policy::{SourceMode, proofs::source_wire};
    let environment = source_wire(SourceMode::Environment);
    let platform = source_wire(SourceMode::Platform);
    assert(environment.0 == 0 && environment.1@ == "environment"@ && platform.0 == 1 && platform.1@ == "platform"@); // checks source_wire_rule as source-wire with check_source_wire_preserves_each_variant in expiry_and_outbound_cutoff_use_the_exact_thirty_second_boundary
}

pub fn check_installed_freshness_at_last_admitted_time() {
    use cma_runtime_policy::{Freshness, proofs::installed_freshness};
    let fresh = installed_freshness(false, 30_000_000_000);
    let too_old = installed_freshness(false, 30_000_000_001);
    let marked = installed_freshness(true, 0);
    assert(fresh is Fresh && too_old == Freshness::Stale && marked == Freshness::Stale); // checks installed_freshness_rule as installed-freshness with check_installed_freshness_at_last_admitted_time in expiry_and_outbound_cutoff_use_the_exact_thirty_second_boundary
}

pub fn check_key_order_checks_the_actual_sequences() {
    use cma_runtime_policy::{RuntimeSwitchKey::{self, GatewayContextDiagnostics, OutboundMessages}, proofs::equal_policy_keys};
    let keys: &[RuntimeSwitchKey] = &[GatewayContextDiagnostics, OutboundMessages];
    let reversed: &[RuntimeSwitchKey] = &[OutboundMessages, GatewayContextDiagnostics];
    let short: &[RuntimeSwitchKey] = &[GatewayContextDiagnostics];
    assert(keys@[0] == GatewayContextDiagnostics && reversed@[0] == OutboundMessages);
    assert(keys@.len() == 2 && short@.len() == 1);
    let exact = equal_policy_keys(keys, keys);
    let wrong = equal_policy_keys(keys, reversed);
    let missing = equal_policy_keys(keys, short);
    assert(exact && !wrong && !missing); // checks equal_policy_keys_rule as equal-policy-keys with check_key_order_checks_the_actual_sequences in registry_membership_and_retired_visibility
}

proof fn gateway_catalog_prefix_without_gateway_keys(keys: Seq<RuntimeSwitchKey>, length: int)
    requires
        0 <= length <= keys.len(),
        forall |index: int| 0 <= index < length ==>
            checked::key_owner(#[trigger] keys[index]) is AgentManager,
    ensures checked::scoped_catalog(Scope::EventGateway, keys.take(length)) == Seq::<RuntimeSwitchKey>::empty(),
    decreases length,
{
    reveal_with_fuel(checked::scoped_catalog, 2);
    if length > 0 {
        gateway_catalog_prefix_without_gateway_keys(keys, length - 1);
        let prefix = keys.take(length);
        assert(prefix.drop_last() =~= keys.take(length - 1));
        assert(prefix.last() == keys[length - 1]);
    }
}

proof fn manager_catalog_prefix_keeps_every_key(keys: Seq<RuntimeSwitchKey>, length: int)
    requires 0 <= length <= keys.len(),
    ensures checked::scoped_catalog(Scope::AgentManager, keys.take(length)) == keys.take(length),
    decreases length,
{
    reveal_with_fuel(checked::scoped_catalog, 2);
    if length > 0 {
        manager_catalog_prefix_keeps_every_key(keys, length - 1);
        let prefix = keys.take(length);
        assert(prefix.drop_last() =~= keys.take(length - 1));
        assert(prefix.last() == keys[length - 1]);
        assert(prefix.drop_last().push(prefix.last()) =~= prefix);
    } else {
        assert(keys.take(length) =~= Seq::<RuntimeSwitchKey>::empty());
    }
}

pub fn check_registry_accepts_retired_key_only_for_retained_identity() {
    use cma_runtime_policy::{
        RuntimeSwitchKey::{self, GatewayContextDiagnostics, OutboundMessages, RetiredContextRetry},
        proofs::{active_catalog, has_retired_key, installed_key_set, live_policy_keys, scoped_catalog},
    };
    let expected: &[RuntimeSwitchKey] = &[GatewayContextDiagnostics, OutboundMessages];
    let with_retired: &[RuntimeSwitchKey] = &[GatewayContextDiagnostics, RetiredContextRetry, OutboundMessages];
    let reversed: &[RuntimeSwitchKey] = &[OutboundMessages, GatewayContextDiagnostics];
    proof {
        let gateway_keys = seq![GatewayContextDiagnostics, OutboundMessages];
        let retained_keys = seq![GatewayContextDiagnostics, RetiredContextRetry, OutboundMessages];
        let reversed_keys = seq![OutboundMessages, GatewayContextDiagnostics];
        assert(expected@ =~= gateway_keys);
        assert(with_retired@ =~= retained_keys);
        assert(reversed@ =~= reversed_keys);
        let catalog = active_catalog();
        assert(catalog.len() == 12);
        assert forall |index: int| 0 <= index < 10 implies
            checked::key_owner(#[trigger] catalog[index]) is AgentManager by {
            assert(catalog[index] != GatewayContextDiagnostics && catalog[index] != OutboundMessages
                && catalog[index] != RetiredContextRetry);
        }
        gateway_catalog_prefix_without_gateway_keys(catalog, 10);
        manager_catalog_prefix_keeps_every_key(catalog, 12);
        reveal_with_fuel(scoped_catalog, 2);
        assert(catalog.take(11).drop_last() =~= catalog.take(10));
        assert(catalog.take(11).last() == GatewayContextDiagnostics);
        assert(scoped_catalog(Scope::EventGateway, catalog.take(11)) =~= seq![GatewayContextDiagnostics]);
        assert(catalog.drop_last() =~= catalog.take(11));
        assert(catalog.last() == OutboundMessages);
        assert(catalog.take(12) =~= catalog);
        assert(scoped_catalog(Scope::EventGateway, catalog) =~= gateway_keys);
        reveal_with_fuel(has_retired_key, 5);
        reveal_with_fuel(live_policy_keys, 5);
        assert(gateway_keys.drop_last() =~= seq![GatewayContextDiagnostics]);
        assert(retained_keys.drop_last() =~= seq![GatewayContextDiagnostics, RetiredContextRetry]);
        assert(reversed_keys.drop_last() =~= seq![OutboundMessages]);
        assert(!has_retired_key(gateway_keys) && has_retired_key(retained_keys) && !has_retired_key(reversed_keys));
        assert(live_policy_keys(gateway_keys) =~= gateway_keys);
        assert(live_policy_keys(retained_keys) =~= gateway_keys);
        assert(live_policy_keys(reversed_keys) =~= reversed_keys);
    }
    let current = installed_key_set(false, expected, Scope::EventGateway);
    let retained = installed_key_set(true, with_retired, Scope::EventGateway);
    let refused = installed_key_set(false, with_retired, Scope::EventGateway);
    let absent = installed_key_set(true, expected, Scope::EventGateway);
    let wrong_order = installed_key_set(false, reversed, Scope::EventGateway);
    let wrong_scope = installed_key_set(false, expected, Scope::AgentManager);
    assert(!wrong_scope && current && retained && !refused && !absent && !wrong_order); // checks installed_key_set_rule as installed-key-set with check_registry_accepts_retired_key_only_for_retained_identity in registry_membership_and_retired_visibility
}

pub fn check_catalog_scope_keeps_only_the_gateway_keys() {
    let gateway = checked::catalog_for_scope(Scope::EventGateway);
    let manager = checked::catalog_for_scope(Scope::AgentManager);
    proof {
        literal_catalog_endpoints();
    }
    assert(gateway@ =~= seq![RuntimeSwitchKey::GatewayContextDiagnostics, RuntimeSwitchKey::OutboundMessages] && manager@.len() == 12 && manager@[0] == RuntimeSwitchKey::ActivityReadSampling); // checks catalog_for_scope_rule as authority-catalog with check_catalog_scope_keeps_only_the_gateway_keys in registry_membership_and_retired_visibility
}

pub fn check_catalog_defaults_keep_the_original_flags() {
    let gateway = checked::catalog_defaults(Scope::EventGateway);
    let manager = checked::catalog_defaults(Scope::AgentManager);
    proof {
        literal_catalog_endpoints();
    }
    assert(gateway@ =~= seq![(RuntimeSwitchKey::GatewayContextDiagnostics, false), (RuntimeSwitchKey::OutboundMessages, true)] && manager@[8] == (RuntimeSwitchKey::SandboxDetailTimings, true) && manager@[0] == (RuntimeSwitchKey::ActivityReadSampling, false)); // checks catalog_defaults_rule as authority-defaults with check_catalog_defaults_keep_the_original_flags in registry_membership_and_retired_visibility
}

proof fn literal_catalog_endpoints()
    ensures
        checked::scoped_catalog(Scope::EventGateway, checked::active_catalog()) =~=
            seq![RuntimeSwitchKey::GatewayContextDiagnostics, RuntimeSwitchKey::OutboundMessages],
        checked::scoped_catalog(Scope::AgentManager, checked::active_catalog()) == checked::active_catalog(),
{
    let catalog = checked::active_catalog();
    assert(catalog.len() == 12);
    assert forall |index: int| 0 <= index < 10 implies
        checked::key_owner(#[trigger] catalog[index]) is AgentManager by {
        assert(catalog[index] != RuntimeSwitchKey::GatewayContextDiagnostics
            && catalog[index] != RuntimeSwitchKey::OutboundMessages
            && catalog[index] != RuntimeSwitchKey::RetiredContextRetry);
    }
    gateway_catalog_prefix_without_gateway_keys(catalog, 10);
    manager_catalog_prefix_keeps_every_key(catalog, 12);
    reveal_with_fuel(checked::scoped_catalog, 2);
    assert(catalog.take(11).drop_last() =~= catalog.take(10));
    assert(catalog.take(11).last() == RuntimeSwitchKey::GatewayContextDiagnostics);
    assert(checked::scoped_catalog(Scope::EventGateway, catalog.take(11)) =~= seq![RuntimeSwitchKey::GatewayContextDiagnostics]);
    assert(catalog.drop_last() =~= catalog.take(11));
    assert(catalog.last() == RuntimeSwitchKey::OutboundMessages);
    assert(catalog.take(12) =~= catalog);
}

pub fn check_initial_platform_uses_the_requested_defaults() {
    let frame = checked::initial_platform::<u64, u64>(Scope::EventGateway);
    proof { literal_catalog_endpoints(); }
    assert(frame.0 == Scope::EventGateway && frame.1@ =~= seq![(RuntimeSwitchKey::GatewayContextDiagnostics, false), (RuntimeSwitchKey::OutboundMessages, true)] && frame.2 matches checked::PolicyState::Platform(None)); // checks initial_platform_rule as initial-platform-frame with check_initial_platform_uses_the_requested_defaults in expiry_and_outbound_cutoff_use_the_exact_thirty_second_boundary
}

pub fn check_wire_key_ordinals_and_names() {
    let first = checked::serialized_key(RuntimeSwitchKey::ActivityReadSampling);
    let retained = checked::serialized_key(RuntimeSwitchKey::RetiredContextRetry);
    assert(first.0 == 0 && first.1@ == "CHRONO_ACTIVITY_OPERATIONAL_READ_SAMPLING_ENABLED"@ && retained.0 == 12 && retained.1@ == "CMAEG_CONTEXT_RETRY_ENABLED"@); // checks wire_key_rule as runtime-key-wire with check_wire_key_ordinals_and_names in registry_wire_names_match_the_catalog
}

pub fn check_slot_for_active_and_retained_keys() {
    let outbound = checked::key_slot(RuntimeSwitchKey::OutboundMessages);
    let retained = checked::key_slot(RuntimeSwitchKey::RetiredContextRetry);
    assert(outbound == 11 && retained == 12); // checks key_slot_rule as runtime-key-slot with check_slot_for_active_and_retained_keys in registry_membership_and_retired_visibility
}

pub fn check_decoded_wire_position_retains_the_original_key() {
    let first = checked::key_from_wire_position(0);
    let retained = checked::key_from_wire_position(12);
    let unknown = checked::key_from_wire_position(13);
    assert(first == Some(RuntimeSwitchKey::ActivityReadSampling) && retained == Some(RuntimeSwitchKey::RetiredContextRetry) && unknown.is_none()); // checks decoded_wire_key as runtime-key-decode with check_decoded_wire_position_retains_the_original_key in registry_wire_names_match_the_catalog
}

pub fn check_failure_wire_preserves_index_and_spelling() {
    let hold = checked::failure_wire(FailurePolicy::HoldLastValid);
    let deny = checked::failure_wire(FailurePolicy::DenyNewWhenStale);
    assert(hold.0 == 0 && hold.1@ == "hold_last_valid"@ && deny.0 == 1 && deny.1@ == "deny_new_when_stale"@); // checks failure_wire_rule as failure-wire-index with check_failure_wire_preserves_index_and_spelling in registry_wire_names_match_the_catalog
}

pub fn check_installation_view_records_typed_slots_and_header() {
    let entries: &[(RuntimeSwitchKey, bool)] = &[
        (RuntimeSwitchKey::OutboundMessages, true),
        (RuntimeSwitchKey::RetiredContextRetry, true),
        (RuntimeSwitchKey::OutboundMessages, false),
    ];
    let header = checked::InstallationHeader {
        epoch: 19, revision: 23, document_schema_version: 1, registry_version: 1,
        defaults_hash: "defaults", scope: Scope::EventGateway, digest: "snapshot",
    };
    let view = checked::installation_view(header, entries);
    proof { reveal_with_fuel(checked::installed_slot, 5); }
    assert(view.epoch == 19 && view.revision == 23 && view.scope == Scope::EventGateway && view.digest@ == "snapshot"@ && view.defaults_hash@ == "defaults"@ && view.values@[0].is_none() && view.values@[11] == Some(false) && view.values@[12] == Some(true)); // checks installation_view_rule as exact-installation-view with check_installation_view_records_typed_slots_and_header in installation_refusals_keep_their_order_and_leave_the_authority_intact
}

pub fn check_current_version_carries_the_observed_identity() {
    let revision = Revision::new(28).unwrap();
    let version = checked::current_version(31u64, revision, "exact defaults".to_owned());
    assert(version.epoch == 31 && checked::revision_number_value(version.revision) == 28 && version.document_schema_version == 1 && version.registry_version == 1 && version.defaults_hash@ == "exact defaults"@); // checks current_version_rule as current-version-frame with check_current_version_carries_the_observed_identity in snapshot_digests_preserve_registry_scope_and_retained_values
}

}

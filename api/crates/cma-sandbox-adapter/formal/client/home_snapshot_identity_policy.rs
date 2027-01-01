use cma_sandbox_adapter::home_snapshot_identity_policy::*;
use vstd::prelude::*;

verus! {

pub fn check_home_snapshot_class(name: &[u8]) {
    let accepted = home_snapshot_class_allowed(name);
    assert(!accepted == ((name@.len() > 0 && (name@[0] == b'-' || name@[name@.len() - 1] == b'-')) // checks home_snapshot_class_rule with home_snapshot_identity_policy::check_home_snapshot_class in home_snapshot_identity::snapshot_class_keeps_its_exact_character_rules
        || exists |i: int| 0 <= i < name@.len() && name@[i] != b'-'
            && !(b'a' <= #[trigger] name@[i] <= b'z') && !(b'0' <= name@[i] <= b'9')));
    let good = home_snapshot_class_allowed(&[b'a', b'-', b'0']);
    let bad = home_snapshot_class_allowed(&[b'a', b'-']);
    assert(good && !bad);
}

pub fn check_home_snapshot_spec(class: &str, source: &str, observed: HomeSnapshotSpec<'_>) {
    let ghost bad = observed.fields != 2 || observed.source_fields != Some(1)
        || observed.class is None || observed.class->Some_0@ != class@
        || observed.source_pvc is None || observed.source_pvc->Some_0@ != source@;
    let accepted = home_snapshot_spec_matches(class, source, observed);
    assert(!accepted == bad); // checks home_snapshot_spec_rule with home_snapshot_identity_policy::check_home_snapshot_spec in home_snapshot_identity::snapshot_rejects_extra_provider_spec_fields
    let good = home_snapshot_spec_matches("class", "source", HomeSnapshotSpec {
        fields: 2, source_fields: Some(1), class: Some("class"), source_pvc: Some("source"),
    });
    let extra = home_snapshot_spec_matches("class", "source", HomeSnapshotSpec {
        fields: 2, source_fields: Some(2), class: Some("class"), source_pvc: Some("source"),
    });
    assert(good && !extra);
}

pub fn check_home_snapshot_health(deleting: bool, controller_error: bool) {
    let observed = home_snapshot_health(deleting, controller_error);
    assert((observed is Releasing) == deleting // checks home_snapshot_health_rule with home_snapshot_identity_policy::check_home_snapshot_health in home_snapshot_identity::snapshot_status_keeps_removal_and_failure_precedence
        && ((observed is CaptureFailed) == (!deleting && controller_error))
        && ((observed is ReadStatus) == (!deleting && !controller_error)));
    let releasing = home_snapshot_health(true, true);
    let failed = home_snapshot_health(false, true);
    assert(releasing is Releasing && failed is CaptureFailed);
}

pub fn check_home_snapshot_capture(captured_at: Option<&str>, ready: bool, content: Option<&str>) {
    let accepted = home_snapshot_capture_valid(captured_at, ready, content);
    assert(!accepted == ((captured_at is None && ready) // checks home_snapshot_capture_rule with home_snapshot_identity_policy::check_home_snapshot_capture in home_snapshot_identity::snapshot_status_keeps_exact_capture_evidence
        || (captured_at is Some && (content is None || content->Some_0@.len() == 0))));
    proof { reveal_strlit("stamp"); reveal_strlit("binding"); }
    let good = home_snapshot_capture_valid(Some("stamp"), true, Some("binding"));
    let absent = home_snapshot_capture_valid(None, true, Some("binding"));
    let unbound = home_snapshot_capture_valid(Some("stamp"), false, None);
    assert(good && !absent && !unbound);
}

pub fn check_home_snapshot_status_field(observed: Option<Option<bool>>) {
    let result = home_snapshot_status_field(observed);
    assert((result == Err(())) == (observed == Some(None)) // checks home_snapshot_status_field_rule with home_snapshot_identity_policy::check_home_snapshot_status_field in home_snapshot_identity::snapshot_status_keeps_exact_capture_evidence
        && (result == Ok(None)) == (observed is None)
        && (result == Ok(Some(false))) == (observed == Some(Some(false)))
        && (result == Ok(Some(true))) == (observed == Some(Some(true))));
    let absent = home_snapshot_status_field::<bool>(None);
    let false_value = home_snapshot_status_field(Some(Some(false)));
    let invalid = home_snapshot_status_field::<bool>(Some(None));
    assert(absent == Ok(None) && false_value == Ok(Some(false)) && invalid == Err(()));
}

}

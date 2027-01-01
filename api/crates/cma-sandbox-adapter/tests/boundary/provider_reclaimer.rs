use cma_sandbox_adapter::provider_reclaimer_capture_scope::{
    reclaimer_capture_scope, ReclaimerCaptureScope, ReclaimerLabels,
};

#[test]
fn capture_scope_checks_name_namespace_and_labels_in_order() {
    use ReclaimerCaptureScope::{CreatorChanged, MissingLabels, ProviderIdChanged, Qualified, ScopeChanged};

    let target = ("runtime", "namespace");
    let name = Some("runtime");
    let namespace = Some("namespace");
    let creator = Some("creator");
    assert!(matches!(reclaimer_capture_scope(target, creator, None, namespace, None), ScopeChanged));
    assert!(matches!(reclaimer_capture_scope(target, creator, name, Some("other"), None), ScopeChanged));
    assert!(matches!(reclaimer_capture_scope(target, creator, name, namespace, None), MissingLabels));
    assert!(matches!(reclaimer_capture_scope(target, creator, name, namespace, Some(ReclaimerLabels {
        sandbox: None,
        creator: None,
    })), ProviderIdChanged));
    assert!(matches!(reclaimer_capture_scope(target, creator, name, namespace, Some(ReclaimerLabels {
        sandbox: name,
        creator: None,
    })), CreatorChanged));
    assert!(matches!(reclaimer_capture_scope(target, None, name, namespace, Some(ReclaimerLabels {
        sandbox: name,
        creator: None,
    })), Qualified));
}

use cma_sandbox_adapter::provider_reclaimer_capture_fields::{
    reclaimer_capture_fields, ReclaimerCaptureFields,
};

#[test]
fn capture_fields_refuse_first_and_keep_exact_values() {
    use ReclaimerCaptureFields::{Captured, MissingGeneration, MissingObjectSpec, MissingUid, MissingVersion};

    assert!(matches!(reclaimer_capture_fields(Some(""), None, None, None::<u8>), MissingUid));
    assert!(matches!(reclaimer_capture_fields(Some("saved"), Some(""), None, None::<u8>), MissingVersion));
    assert!(matches!(reclaimer_capture_fields(Some("saved"), Some("3"), Some(0), None::<u8>), MissingGeneration));
    assert!(matches!(reclaimer_capture_fields(Some("saved"), Some("3"), Some(1), None::<u8>), MissingObjectSpec));
    assert!(matches!(reclaimer_capture_fields(Some("saved"), Some("3"), Some(1), Some(37u8)), Captured("saved", "3", 1, 37)));
}

use cma_sandbox_adapter::provider_reclaimer_delete_failure::{
    reclaimer_delete_failure, ReclaimerDeleteFailure,
};

#[test]
fn delete_retry_obeys_the_observed_reason_and_attempt_budget() {
    use ReclaimerDeleteFailure::{ConfirmedAbsent, Refuse, Refresh};

    assert!(matches!(reclaimer_delete_failure(Some((409, "NotFound")), 0, 3), ConfirmedAbsent));
    assert!(matches!(reclaimer_delete_failure(Some((404, "Forbidden")), 0, 3), Refuse));
    assert!(matches!(reclaimer_delete_failure(Some((409, "Conflict")), 1, 3), Refresh));
    assert!(matches!(reclaimer_delete_failure(Some((409, "Conflict")), 2, 3), Refuse));
    assert!(matches!(reclaimer_delete_failure(None, 0, 3), Refuse));
    assert!(matches!(reclaimer_delete_failure(Some((409, "Conflict")), 0, 0), Refuse));
}

use cma_sandbox_adapter::provider_reclaimer_confirmation::{
    reclaimer_confirmation, ReclaimerConfirmation,
};

#[test]
fn confirmation_requires_the_original_uid() {
    assert!(matches!(
        reclaimer_confirmation("saved", None),
        ReclaimerConfirmation::Absent
    ));
    assert!(matches!(
        reclaimer_confirmation("saved", Some(None)),
        ReclaimerConfirmation::MissingUid
    ));
    assert!(matches!(
        reclaimer_confirmation("saved", Some(Some(""))),
        ReclaimerConfirmation::MissingUid
    ));
    assert!(matches!(
        reclaimer_confirmation("saved", Some(Some("saved"))),
        ReclaimerConfirmation::WaitForOriginal
    ));
    assert!(matches!(
        reclaimer_confirmation("saved", Some(Some("saved-new"))),
        ReclaimerConfirmation::Absent
    ));
}

use cma_sandbox_adapter::provider_reclaimer_refresh::{reclaimer_refresh, ReclaimerIdentity};

#[test]
fn refresh_preserves_the_complete_identity() {
    use cma_sandbox_adapter::home_export_job_shape::ExportShapeField::{Count, Text};
    let original = [Count(1), Text("label"), Text("value"), Count(1), Text("owner")];
    let changed_label = [Count(1), Text("label"), Text("other"), Count(1), Text("owner")];
    let changed_owner = [Count(1), Text("label"), Text("value"), Count(1), Text("other")];
    for (current_uid, current_generation, shape, spec, expected) in [
        ("original", 3, &original, true, Some(29)),
        ("replacement", 3, &original, true, None),
        ("original", 4, &original, true, None),
        ("original", 3, &changed_label, true, None),
        ("original", 3, &changed_owner, true, None),
        ("original", 3, &original, false, None),
    ] {
        assert_eq!(reclaimer_refresh(
            ReclaimerIdentity { uid: "original", generation: 3 },
            ReclaimerIdentity { uid: current_uid, generation: current_generation },
            &original, shape, spec, 29,
        ), expected);
    }
}

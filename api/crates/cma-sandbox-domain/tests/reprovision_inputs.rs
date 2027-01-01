use cma_sandbox_domain::binding::reprovision::{
    bounded_id, unix_seconds, BindingPreparationIntent,
};
use cma_types::{CoreError, SubjectId};

#[test]
fn preparation_identifier_keeps_the_policy_alphabet_and_byte_limit() {
    assert!(bounded_id("Az09_-:."));
    assert!(bounded_id(&"Z".repeat(512)));
    for value in ["", "a/", "a ", "界", "\0"] {
        assert!(!bounded_id(value));
    }
    assert!(!bounded_id(&"Z".repeat(513)));
}

#[test]
fn preparation_timestamp_uses_exact_signed_utc_seconds() {
    assert_eq!(unix_seconds("1970-01-01T00:00:00Z"), Some(0));
    assert_eq!(unix_seconds("9999-12-31T23:59:59Z"), Some(253402300799));
    for value in [
        "",
        "1969-12-31T23:59:59Z",
        "2026-02-29T23:59:59Z",
        "2026-12-31T23:59:59+00:00",
    ] {
        assert_eq!(unix_seconds(value), None);
    }
}

#[test]
fn preparation_intent_validates_shape_before_time() {
    let digest = "a".repeat(64);
    let intent = BindingPreparationIntent {
        version: 1,
        admission_id: "admit:1".into(),
        target_id: "event.1".into(),
        request_hash: digest.clone(),
        binding_id: "binding-1".into(),
        owner: SubjectId("owner:1".into()),
        manager: SubjectId("manager:1".into()),
        generation: 1,
        binding_revision: 1,
        binding_digest: digest.clone(),
        sandbox_digest: digest.clone(),
        workspace_digest: digest,
        admitted_at: 1,
        expires_at: 604_801,
    };
    assert_eq!(intent.validate(), Ok(()));
    assert_eq!(intent.require_current(1), Ok(()));
    assert_eq!(intent.require_current(604_800), Ok(()));
    let conflict = Err(CoreError::InvalidState(
        "binding preparation authority changed or is not terminal".into(),
    ));
    assert_eq!(intent.require_current(0), conflict);
    assert_eq!(intent.require_current(604_801), conflict);
    let invalid = Err(CoreError::InvalidRequest(
        "invalid binding preparation proof".into(),
    ));
    for damaged in [
        BindingPreparationIntent {
            version: 2,
            ..intent.clone()
        },
        BindingPreparationIntent {
            binding_revision: 0,
            ..intent.clone()
        },
        BindingPreparationIntent {
            binding_id: "binding:1".into(),
            ..intent.clone()
        },
        BindingPreparationIntent {
            workspace_digest: "A".repeat(64),
            ..intent.clone()
        },
        BindingPreparationIntent {
            expires_at: 604_802,
            ..intent.clone()
        },
    ] {
        assert_eq!(damaged.validate(), invalid);
        assert_eq!(damaged.require_current(604_803), invalid);
    }
}

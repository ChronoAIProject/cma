use cma_sandbox_adapter::{
    native_claim_home_recovery::ClaimFields,
    native_vct_recovery::{recovered_native_attachment, recovery_origin, NativeRecoveryError},
    native_vct_recovery_policy::MemberSpecError,
    NATIVE_HOME_ANNOTATION,
};
use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::api::DynamicObject;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
struct Origin {
    request: String,
    name: String,
    uid: String,
    member: Option<String>,
}

fn fields(origin: &Origin) -> ClaimFields<'_, String> {
    ClaimFields {
        request: &origin.request,
        name: &origin.name,
        uid: &origin.uid,
        member: origin.member.as_deref(),
    }
}

fn resource(uid: &str, deleting: bool, origin: Option<Value>) -> DynamicObject {
    serde_json::from_value(json!({
        "metadata": {
            "name": "claim",
            "uid": uid,
            "deletionTimestamp": deleting.then_some("2026-12-31T21:00:00Z"),
            "annotations": origin.map(|origin| json!({(NATIVE_HOME_ANNOTATION): origin.to_string()})),
        },
    })).unwrap()
}

#[test]
fn receipt_name_requires_the_exact_v2_match() {
    use cma_sandbox_adapter::native_vct_recovery_policy::native_receipt_claim_name;
    for (original, observed, selected) in [
        (Some("legacy"), "v2", Some("v2")),
        (Some("legacy"), "v2-other", Some("legacy")),
        (None, "v2", Some("v2")),
        (None, "other", None),
    ] {
        let result = native_receipt_claim_name(original.map(str::to_owned), observed, "v2".into());
        assert_eq!(result.as_deref(), selected);
    }
}

#[test]
fn vct_requires_live_original_claim_and_exact_origin() {
    let original = Origin {
        request: "request".into(),
        name: "claim".into(),
        uid: "uid".into(),
        member: Some("member".into()),
    };
    let wanted = json!({"name":"claim","uid":"uid","member":"member","request":"request"});
    let accepted = recovery_origin(
        fields(&original),
        Some(resource("uid", false, Some(wanted.clone()))),
        |_| Ok::<_, ()>(()),
        fields,
    );
    assert!(matches!(accepted, Ok(Some(origin)) if origin.member.as_deref() == Some("member")));
    let missing = recovery_origin(
        fields(&original),
        None,
        |_| -> Result<(), ()> { panic!() },
        fields,
    );
    assert!(matches!(missing, Ok(None)));
    let deleting = recovery_origin(
        fields(&original),
        Some(resource("uid", true, Some(wanted.clone()))),
        |_| -> Result<(), ()> { panic!() },
        fields,
    );
    assert!(matches!(deleting, Ok(None)));
    let replaced = Some(resource("other", false, Some(wanted.clone())));
    let validation_error = recovery_origin(
        fields(&original),
        replaced.clone(),
        |_| Err("invalid shape"),
        fields,
    );
    assert!(matches!(
        validation_error,
        Err(NativeRecoveryError::Authority("invalid shape"))
    ));
    let validation_ok = recovery_origin(fields(&original), replaced, |_| Ok::<_, ()>(()), fields);
    assert!(matches!(
        validation_ok,
        Err(NativeRecoveryError::Rejected("native claim UID changed"))
    ));
    let mut wrong = wanted;
    wrong["member"] = json!("other");
    let mismatch = recovery_origin(
        fields(&original),
        Some(resource("uid", false, Some(wrong))),
        |_| Ok::<_, ()>(()),
        fields,
    );
    assert!(matches!(
        mismatch,
        Err(NativeRecoveryError::Rejected(
            "native home belongs to another claim"
        ))
    ));

    let same: DynamicObject = serde_json::from_value(json!({"metadata":{"name":"claim"}})).unwrap();
    let neighbor: DynamicObject =
        serde_json::from_value(json!({"metadata":{"name":"neighbor"}})).unwrap();
    assert!(
        cma_sandbox_adapter::native_vct_recovery::native_recovery_claim::<()>("claim", &same)
            .is_ok()
    );
    assert!(
        cma_sandbox_adapter::native_vct_recovery::native_recovery_claim::<()>("claim", &neighbor)
            .is_err()
    );
}

#[test]
fn vct_member_and_volume_errors_precede_drift() {
    let member = resource("member", false, None);
    let volume = PersistentVolumeClaim::default();
    for (spec, pvc, attachment, message) in [
        (
            Err(MemberSpecError::Refused("member")),
            Err("read"),
            Ok(5),
            Some("member"),
        ),
        (
            Err(MemberSpecError::Drifted),
            Err("read"),
            Ok(5),
            Some("read"),
        ),
        (
            Err(MemberSpecError::Drifted),
            Ok(Some(volume.clone())),
            Err("attachment"),
            Some("attachment"),
        ),
        (
            Err(MemberSpecError::Drifted),
            Ok(Some(volume.clone())),
            Ok(5),
            Some("drift"),
        ),
        (Ok(true), Ok(Some(volume)), Ok(5), None),
    ] {
        let result = recovered_native_attachment(
            Ok(Some(member.clone())),
            pvc,
            |_| Ok(spec),
            |_| attachment,
            "drift",
        );
        if let Some(expected) = message {
            assert!(
                matches!(result, Err(NativeRecoveryError::Authority(error)) if error == expected)
            );
        } else {
            assert!(matches!(result, Ok(Some(5))));
        }
    }
    let gone = recovered_native_attachment(
        Ok(Some(resource("member", true, None))),
        Err("read"),
        |_| -> Result<_, &str> { panic!("deleted member was validated") },
        |_| -> Result<(), &str> { panic!("volume reached despite deleted member") },
        "drift",
    );
    assert!(matches!(gone, Ok(None)));
    let no_spec = recovered_native_attachment(
        Ok(Some(member)),
        Err("read"),
        |_| Ok(Ok(false)),
        |_| -> Result<(), &str> { panic!("no member spec should reach the volume") },
        "drift",
    );
    assert!(matches!(no_spec, Ok(None)));
}

#[test]
fn known_home_origin_and_readiness_keep_original_results() {
    use cma_sandbox_adapter::native_vct_recovery_policy::{known_native_home_origin, ready_native_attachment};

    assert_eq!(known_native_home_origin(None::<(u8, bool)>), Ok(None));
    assert_eq!(known_native_home_origin(Some((7, true))), Ok(Some(7)));
    assert_eq!(known_native_home_origin(Some((9, false))), Err(()));
    assert_eq!(ready_native_attachment(false, 5), None);
    assert_eq!(ready_native_attachment(true, 9), Some(9));
}

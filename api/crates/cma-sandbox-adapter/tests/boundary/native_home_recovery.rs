use cma_sandbox_adapter::{
    native_claim_home_recovery::{recover_legacy_home, ClaimFields, HomeRecoveryError},
    NATIVE_HOME_ANNOTATION,
};
use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
struct Origin {
    request: String,
    claim: String,
    uid: String,
    member: Option<String>,
}

fn fields(origin: &Origin) -> ClaimFields<'_, String> {
    ClaimFields {
        request: &origin.request,
        name: &origin.claim,
        uid: &origin.uid,
        member: origin.member.as_deref(),
    }
}

fn pvc(origin: Option<String>) -> PersistentVolumeClaim {
    serde_json::from_value(json!({
        "metadata": {
            "name":"captured-pvc",
            "annotations": origin.map(|encoded| json!({(NATIVE_HOME_ANNOTATION): encoded})),
        },
    }))
    .unwrap()
}

#[tokio::test]
async fn recovery_matches_the_persisted_origin() {
    let expected = Origin {
        request: "request".into(),
        claim: "original-claim".into(),
        uid: "retained-uid".into(),
        member: None,
    };
    for (observed, member, result) in [
        (
            json!({"request":"request","claim":"original-claim","uid":"retained-uid","member":"late"}),
            None,
            true,
        ),
        (
            json!({"request":"request","claim":"original-claim","uid":"retained-uid","member":"bound"}),
            Some("bound"),
            true,
        ),
        (
            json!({"request":"request","claim":"original-claim","uid":"retained-uid","member":"other"}),
            Some("bound"),
            false,
        ),
        (
            json!({"request":"request","claim":"original-claim","uid":"replacement","member":"late"}),
            None,
            false,
        ),
        (
            json!({"request":"foreign","claim":"original-claim","uid":"retained-uid","member":"late"}),
            None,
            false,
        ),
    ] {
        let original = ClaimFields {
            member,
            ..fields(&expected)
        };
        let attempt = recover_legacy_home(
            original,
            "original-claim",
            async { Ok::<_, ()>(Some(pvc(Some(observed.to_string())))) },
            fields,
            |volume| {
                assert!(result, "foreign origin reached receipt construction");
                Ok(volume.metadata.name.clone().unwrap())
            },
        )
        .await;
        if result {
            assert!(matches!(attempt, Ok(Some(name)) if name == "captured-pvc"));
        } else {
            assert!(matches!(
                attempt,
                Err(HomeRecoveryError::Rejected(
                    "native home does not belong to the recorded claim"
                ))
            ));
        }
    }

    let missing = recover_legacy_home(
        fields(&expected),
        "original-claim",
        async { Ok::<_, ()>(None) },
        fields,
        |_| -> Result<(), ()> { panic!("missing lookup reached receipt construction") },
    )
    .await;
    assert!(matches!(missing, Ok(None)));

    let refuted = recover_legacy_home(
        fields(&expected),
        "neighbor",
        async { unreachable!("foreign claim reached the provider lookup") },
        fields,
        |_| Ok::<_, ()>(()),
    )
    .await;
    assert!(matches!(
        refuted,
        Err(HomeRecoveryError::Rejected(
            "native claim receipt is invalid"
        ))
    ));

    for (annotation, expected_message) in [
        (None, "native home origin is missing"),
        (Some("not-json".into()), "native home origin is invalid"),
    ] {
        let outcome = recover_legacy_home(
            fields(&expected),
            "original-claim",
            async { Ok::<_, ()>(Some(pvc(annotation))) },
            fields,
            |_| -> Result<(), ()> { panic!("bad origin reached receipt construction") },
        )
        .await;
        assert!(
            matches!(outcome, Err(HomeRecoveryError::Rejected(message)) if message == expected_message)
        );
    }
}

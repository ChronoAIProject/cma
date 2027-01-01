use super::*;
use crate::provider::home_volumes::tests::{claim, request, row, serve, status, template};
use serde_json::{json, Value};

fn original(store: &PersistentHomeVolumes) -> HomeProvisionReceipt {
    let claim = claim("11", "original-claim-uid");
    HomeProvisionReceipt {
        provider_scope: store.allocation_scope().unwrap(),
        home: HomeVolumeAttachment {
            request: request(),
            receipt: identity::validate_claim("cma-test", "deployment", &request(), &claim)
                .unwrap(),
        },
        operation_id: "original-create".into(),
        creation_resource_version: "11".into(),
        creation_response_sha256: crate::provider_request_digest(&claim).unwrap(),
    }
}

#[tokio::test]
async fn original_home_creation_requires_actual_post_acknowledgement() {
    let operation = "home-original-dispatch";
    let mut created = claim("11", "original-claim-uid");
    created.metadata.labels.as_mut().unwrap().insert(
        DISPATCH_LABEL.into(),
        crate::provider::dispatch_marker(operation).unwrap(),
    );
    let fixture = serve(vec![template(), status(404), row(created)]).await;
    let proof = fixture
        .store
        .prepare_receipted(&request(), operation)
        .await
        .unwrap();
    assert_eq!(
        proof.home().receipt.storage_generation,
        "original-claim-uid"
    );
    assert_eq!(
        proof.provider_scope(),
        &fixture.store.allocation_scope().unwrap()
    );
    assert_eq!(proof.creation_resource_version, "11");
    let requests = fixture.finish().await;
    assert!(requests[2].starts_with("POST /api/v1/namespaces/cma-test/persistentvolumeclaims"));
    for replies in [
        vec![template(), row(claim("11", "existing-uid"))],
        vec![template(), status(404), status(409)],
        vec![template(), status(404), status(500)],
    ] {
        let count = replies.len();
        let fixture = serve(replies).await;
        assert!(fixture
            .store
            .prepare_receipted(&request(), operation)
            .await
            .is_err());
        assert_eq!(fixture.finish().await.len(), count);
    }
}

#[tokio::test]
async fn original_home_refuses_incomplete_or_releasing_claim_evidence() {
    let operation = "home-original-dispatch";
    for failure in ["marker", "version", "deleting"] {
        let mut created = claim("11", "original-claim-uid");
        let marker = if failure == "marker" {
            "different-operation".into()
        } else {
            crate::provider::dispatch_marker(operation).unwrap()
        };
        created.metadata.labels.as_mut().unwrap().insert(DISPATCH_LABEL.into(), marker);
        if failure == "version" {
            created.metadata.resource_version = None;
        }
        if failure == "deleting" {
            created.metadata.deletion_timestamp = serde_json::from_value(json!("2026-12-31T00:00:00Z")).unwrap();
        }
        let fixture = serve(vec![template(), status(404), row(created)]).await;
        assert!(matches!(fixture.store.prepare_receipted(&request(), operation).await,
            Err(AdapterError::Rejected(message)) if message == "original home creation response is invalid"));
        assert_eq!(fixture.finish().await.len(), 3);
    }
    let mut releasing = claim("11", "original-claim-uid");
    releasing.metadata.deletion_timestamp = serde_json::from_value(json!("2026-12-31T00:00:00Z")).unwrap();
    let fixture = serve(vec![template(), row(releasing)]).await;
    assert!(matches!(fixture.store.prepare(&request()).await,
        Err(AdapterError::Unavailable(message)) if message == "durable home is being released"));
    assert_eq!(fixture.finish().await.len(), 2);
}

#[tokio::test]
async fn original_home_delete_ack_and_claim_absence_use_only_namespaced_pvc_authority() {
    let fixture = serve(vec![
        row(claim("12", "original-claim-uid")),
        status(200),
        row(claim("13", "original-claim-uid")),
        status(404),
    ])
    .await;
    let pin = original(&fixture.store);
    let ack = fixture
        .store
        .delete_original_home(&pin, "delete-original-home")
        .await
        .unwrap();
    assert_eq!(ack.original(), &pin);
    assert!(fixture.store.observe_home_finality(&ack).await.is_err());
    let finality = fixture.store.observe_home_finality(&ack).await.unwrap();
    finality.validate().unwrap();
    assert_eq!(finality.delete_receipt(), ack);
    assert_eq!(
        finality.cleanup_scope,
        crate::HomeCleanupScope::NamespacedClaim
    );
    let serialized = serde_json::to_value(&finality).unwrap();
    assert_eq!(serialized["cleanup_scope"], "namespaced_claim");
    assert!(!serialized
        .as_object()
        .unwrap()
        .contains_key("backing_absence"));
    let requests = fixture.finish().await;
    assert!(requests.iter().all(|request| request
        .split("\r\n")
        .next()
        .unwrap()
        .contains("/api/v1/namespaces/cma-test/persistentvolumeclaims/")));
    assert!(requests[1].starts_with("DELETE "));
    let body: Value = serde_json::from_str(requests[1].split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(
        body["preconditions"],
        json!({"uid":"original-claim-uid","resourceVersion":"12"})
    );
    assert_eq!(body["propagationPolicy"], "Foreground");
}

#[tokio::test]
async fn original_home_delete_refuses_foreign_scope_or_invalid_operation_before_io() {
    let fixture = serve(Vec::new()).await;
    let original = original(&fixture.store);
    let mut foreign = original.clone();
    foreign.provider_scope = crate::HomeVolumeScope::from_authority("direct-pvc", &["foreign"])
        .unwrap();
    foreign.validate().unwrap();
    for (pin, operation_id) in [(&original, " leading-space"), (&foreign, "delete-original-home")] {
        assert!(matches!(
            fixture.store.delete_original_home(pin, operation_id).await,
            Err(AdapterError::Rejected(message))
                if message == "original home deletion identity is unavailable or changed"
        ));
    }
    assert!(fixture.finish().await.is_empty());
}

#[tokio::test]
async fn original_home_delete_refuses_an_unfenced_or_releasing_claim_before_delete() {
    let empty_version = claim("", "original-claim-uid");
    let mut missing_version = empty_version.clone();
    missing_version.metadata.resource_version = None;
    let mut deleting = claim("12", "original-claim-uid");
    deleting.metadata.deletion_timestamp = serde_json::from_value(json!("2026-12-31T00:00:00Z")).unwrap();
    for current in [empty_version, missing_version, deleting] {
        let fixture = serve(vec![row(current)]).await;
        let original = original(&fixture.store);
        assert!(matches!(fixture.store.delete_original_home(&original, "delete-original-home").await,
            Err(AdapterError::Rejected(message)) if message == "original home deletion identity is unavailable or changed"));
        let requests = fixture.finish().await;
        assert_eq!(requests.len(), 1);
        assert!(requests[0].starts_with("GET "));
    }
}

#[tokio::test]
async fn original_home_foreign_uid_absent_before_ack_and_lost_delete_ack_remain_held() {
    for replies in [
        vec![row(claim("12", "replacement-claim-uid"))],
        vec![status(404)],
        vec![row(claim("12", "original-claim-uid")), status(404)],
        vec![row(claim("12", "original-claim-uid")), status(409)],
        vec![row(claim("12", "original-claim-uid")), status(500)],
    ] {
        let count = replies.len();
        let fixture = serve(replies).await;
        assert!(fixture
            .store
            .delete_original_home(&original(&fixture.store), "delete-original-home")
            .await
            .is_err());
        let requests = fixture.finish().await;
        assert_eq!(requests.len(), count);
        if count == 1 {
            assert!(requests[0].starts_with("GET "));
        }
    }
    for response in [row(claim("14", "replacement-claim-uid")), status(403)] {
        let fixture = serve(vec![response]).await;
        let ack = crate::HomeDeleteReceipt {
            original: original(&fixture.store),
            operation_id: "delete-original-home".into(),
            resource_version: "12".into(),
            response_sha256: "a".repeat(64),
        };
        assert!(fixture.store.observe_home_finality(&ack).await.is_err());
        fixture.finish().await;
    }
}

#[tokio::test]
async fn ordinary_dispatched_home_recovery_preserves_the_disk_without_minting_post_evidence() {
    let operation = "create-home";
    let mut disk = claim("11", "original-claim-uid");
    disk.metadata.labels.as_mut().unwrap().insert(
        DISPATCH_LABEL.into(),
        crate::provider::dispatch_marker(operation).unwrap(),
    );
    for (replies, acknowledged) in [
        (vec![template(), status(404), row(disk.clone())], true),
        (vec![template(), row(disk.clone())], false),
        (vec![template(), status(404), status(409), row(disk)], false),
    ] {
        let count = replies.len();
        let fixture = serve(replies).await;
        let (receipt, evidence) = fixture
            .store
            .plan_dispatch(&request(), operation)
            .await
            .unwrap()
            .finish()
            .await
            .unwrap();
        assert_eq!(receipt.storage_generation, "original-claim-uid");
        assert_eq!(evidence.is_some(), acknowledged);
        if let Some(evidence) = evidence {
            evidence.validate().unwrap();
            assert_eq!(evidence.home().receipt, receipt);
            assert_eq!(evidence.operation_id(), operation);
        }
        assert_eq!(fixture.finish().await.len(), count);
    }
}

#[tokio::test]
async fn applied_home_post_with_unavailable_response_recovers_by_get() {
    let fixture = serve(vec![
        template(),
        status(404),
        status(503),
        row(claim("1", "original")),
    ])
    .await;
    let request = request();
    let (receipt, ack) = fixture
        .store
        .plan_dispatch(&request, "create-home")
        .await
        .unwrap()
        .finish()
        .await
        .unwrap();
    assert_eq!(receipt.storage_generation, "original");
    assert!(
        ack.is_none(),
        "a recovered disk has no creation acknowledgement"
    );
    let calls = fixture.finish().await;
    assert_eq!(
        calls
            .iter()
            .map(|line| line.split_ascii_whitespace().next().unwrap())
            .collect::<Vec<_>>(),
        ["GET", "GET", "POST", "GET"]
    );
}

#[tokio::test]
async fn replay_reads_only_the_scoped_pvc_including_on_absence_and_errors() {
    for (response, uid) in [
        (status(404), None),
        (status(500), None),
        (row(claim("11", "original")), Some("original")),
    ] {
        let fixture = serve(vec![template(), response]).await;
        let request = request();
        let receipt = fixture
            .store
            .plan_dispatch(&request, "create-home")
            .await
            .and_then(HomePreparation::observed);
        match uid {
            Some(uid) => assert_eq!(receipt.unwrap().storage_generation, uid),
            None => assert!(receipt.is_err()),
        }
        let calls = fixture.finish().await;
        assert_eq!(calls.len(), 2);
        assert!(calls.iter().all(|c| c.starts_with("GET ")));
        assert!(calls[1].starts_with("GET /api/v1/namespaces/cma-test/persistentvolumeclaims/"));
    }
}

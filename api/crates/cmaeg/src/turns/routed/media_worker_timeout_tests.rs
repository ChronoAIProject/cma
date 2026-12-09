use super::*;
use crate::turns::routed::{
    media_response_store::NativeOutcome, MediaContinuationReceipt, MediaUploadReceipt,
};

#[tokio::test]
async fn timeout_prevents_new_media_post_and_retains_ambiguous_admitted_supplement() {
    let mut activity = fixture::custom(None);
    let cmaeg_core::activity::ActivityKind::Event { attachments, .. } = &mut activity.kind else {
        unreachable!()
    };
    attachments.push(serde_json::from_value(json!({"reference":"file","kind":"file","filename":"file.txt","source":{"type":"inline","pointer":"/file"}})).unwrap());
    let setup = Setup::with_request(
        supported(),
        fixture::request(
            |v| {
                v["provider"]["target"] =
                    json!({"type":"existing_agent","agent_id":"agt_existing"});
            },
            activity,
        ),
    )
    .await;
    let _parent = accepted(&setup).await;
    let store = MediaObligationStore(setup.journal().clone());
    store
        .initialize(&setup.plan, setup.target(), 0, None, None)
        .await
        .unwrap();
    let mut lease = store
        .claim(&setup.plan, setup.target(), 0, "media-timeout")
        .await
        .unwrap();
    let original = MediaArtifactClaim {
        attachment_index: 0,
        kind: MediaContinuationKind::Original,
        content_sha256: sha256(b"file"),
        source_sha256: sha256(b"file"),
        name: "file.txt".into(),
        media_type: "text/plain".into(),
        size_bytes: 4,
        text_sha256: None,
    };
    store
        .freeze_original(&mut lease, original.clone())
        .await
        .unwrap();
    store
        .record_upload(
            &mut lease,
            MediaUploadReceipt {
                id: "att_fixture".into(),
                agent_id: "agt_existing".into(),
                name: "file.txt".into(),
                path: "/home/attachments/agt_existing/att_fixture/file.txt".into(),
                size_bytes: 4,
                media_type: "text/plain".into(),
                sha256: sha256(b"file"),
            },
        )
        .await
        .unwrap();
    store
        .freeze_supplement(&mut lease, original, "")
        .await
        .unwrap();
    let http = HttpServer::start().await;
    let worker = MediaWorker {
        index: MediaWorkIndex::new(setup.journal().clone(), setup.server.store()),
        plans: setup.server.store(),
        store: store.clone(),
        authority: setup.current.clone(),
        providers: http.client(true, Duration::from_secs(2)),
        media: inline_media(),
        delivery: Arc::new(NoDelivery),
        worker: "media-timeout".into(),
    };
    setup
        .server
        .change(&setup.target().id, |value| value["timed_out"] = true.into());
    assert_eq!(
        worker
            .submit(
                &setup.plan,
                setup.target(),
                &mut lease,
                MediaContinuationKind::Original
            )
            .await,
        Err(ExecutionError::Expired)
    );
    assert!(http.seen().is_empty());
    assert!(lease.state().supplements[0].admission.is_none());

    // A POST already accepted before the timeout can still publish its exact receipt.
    store
        .record_submission(
            &mut lease,
            MediaContinuationKind::Original,
            MediaContinuationReceipt {
                command_id: "cmd_media".into(),
                response_id: "resp_media".into(),
                metadata: [
                    ("cma_parent_command_id", "cmd_parent"),
                    ("cma_parent_response_id", "resp_1"),
                    ("cma_parent_fingerprint", "parent_fingerprint"),
                    ("cma_artifact_id", "0:original"),
                    ("cma_command_fingerprint", "media_fingerprint"),
                ]
                .into_iter()
                .map(|(k, v)| (k.into(), v.into()))
                .collect(),
            },
        )
        .await
        .unwrap();
    let mut response = store
        .freeze_media_response(
            &lease,
            MediaContinuationKind::Original,
            "completed",
            "retained answer",
            None,
        )
        .await
        .unwrap();
    response.native = NativeOutcome::Unknown;
    store
        .record_media_response(&lease, &mut response)
        .await
        .unwrap();
    assert_eq!(
        worker
            .process_attachment(&setup.plan, setup.target(), &mut lease, (false, true, true))
            .await,
        Err(ExecutionError::Uncertain)
    );
    assert_eq!(
        lease.state().supplements[0]
            .admission
            .as_ref()
            .unwrap()
            .response_id,
        "resp_media"
    );
    assert!(lease.state().refusal.is_none());
    assert!(!lease.state().supplements[0].settled);
    assert!(matches!(
        store
            .media_response(&lease, MediaContinuationKind::Original)
            .await
            .unwrap()
            .unwrap()
            .native,
        NativeOutcome::Unknown
    ));
    assert!(http.seen().is_empty());
}

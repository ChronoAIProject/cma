use super::*;
use axum::body::to_bytes;

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn prepared_legacy_answers_return_unique_references_at_any_turn_length() {
    for (span, suffix, tool_bytes, requires_preparation) in [
        (2047, 1, 8, false),
        (2048, 1, 8, false),
        (2049, 1, 8, true),
        (10_000, 1, 8, true),
        (131, 127, 8, false),
        (132, 128, 8, false),
        (133, 129, 8, true),
        (22, 1, 200_000, false),
        (24, 1, 200_000, true),
        (5, 1, 4 * 1024 * 1024, true),
    ] {
        let fixture = Fixture::new(span, suffix, tool_bytes).await;
        let owner = &fixture.agent.owner;
        let (status, result) = fixture.request(owner.clone()).await;
        if requires_preparation {
            assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{result}");
            assert_eq!(result["code"], "answer_preparation_required");
            assert!(result.get("items").is_none());
            assert_eq!(fixture.advance().await.unwrap(), "preparing");
            assert!(fixture
                .store
                .agent_log_prepared_answer(&fixture.agent, fixture.answer)
                .await
                .unwrap()
                .is_none());
        } else {
            fixture.assert_one_reference(status, &result);
        }
        fixture.prepare().await;
        assert_eq!(fixture.advance().await.unwrap(), "ready");
        fixture.commands.lock().unwrap().clear();
        let (status, list) = fixture.request(owner.clone()).await;
        fixture.assert_one_reference(status, &list);
        let points: Vec<_> = fixture
            .commands
            .lock()
            .unwrap()
            .iter()
            .filter(|command| command.get_str("find").ok() == Some(AGENT_LOG))
            .map(|command| command.get_i64("seq").unwrap())
            .collect();
        assert_eq!(
            points,
            [START as i64, fixture.answer as i64, (START + span) as i64]
        );
        let delivery = list["items"][0]["id"].as_str().unwrap();
        let response = fixture
            .get(owner.clone(), &format!("/{delivery}/download"))
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(to_bytes(response.into_body(), 3).await.unwrap(), "abc");
        assert_eq!(
            fixture.request(SubjectId::new("other-owner")).await.0,
            StatusCode::NOT_FOUND
        );
        fixture.cleanup().await;
    }
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn legacy_answer_preparation_resumes_with_independent_clients() {
    let fixture = Fixture::new(2049, 129, 0).await;
    let (left, _) = database("legacy_answer_left").await;
    let (right, _) = database("legacy_answer_right").await;
    assert_eq!(fixture.advance_with(&left).await.unwrap(), "preparing");
    drop(left);
    let (replacement, _) = database("legacy_answer_replacement").await;
    let results = tokio::join!(
        fixture.advance_with(&right),
        fixture.advance_with(&replacement)
    );
    assert!(matches!(results.0, Ok("preparing")) || matches!(results.1, Ok("preparing")));
    for result in [&results.0, &results.1] {
        assert!(matches!(
            result,
            Ok("preparing") | Err(SandboxStoreError::Conflict | SandboxStoreError::Unavailable(_))
        ));
    }
    let proofs = replacement
        .database(&fixture.name)
        .collection::<Document>(legacy_answer::COLLECTION);
    assert_eq!(proofs.count_documents(doc! {}).await.unwrap(), 1);
    let page = proofs.find_one(doc! {}).await.unwrap().unwrap();
    let phase = page.get_document("phase").unwrap();
    assert_eq!(phase.get_str("state").unwrap(), "prefix");
    let pages = 1 + [results.0.is_ok(), results.1.is_ok()]
        .into_iter()
        .filter(|completed| *completed)
        .count() as i64;
    assert_eq!(
        phase.get_i64("before").unwrap(),
        fixture.answer as i64 - pages * 64
    );
    let (status, problem) = fixture.request(fixture.agent.owner.clone()).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(problem["code"], "answer_preparation_required");
    fixture.prepare_with(&replacement).await;
    let ready = proofs.find_one(doc! {}).await.unwrap().unwrap();
    assert_eq!(fixture.advance_with(&right).await.unwrap(), "ready");
    assert_eq!(proofs.find_one(doc! {}).await.unwrap(), Some(ready));
    let (status, result) = fixture.request(fixture.agent.owner.clone()).await;
    fixture.assert_one_reference(status, &result);
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set with test commands"]
async fn uncertain_legacy_preparation_commit_exposes_only_a_complete_page() {
    let fixture = Fixture::new(133, 129, 0).await;
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let admin = Client::with_uri_str(&uri).await.unwrap();
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    let app = format!("legacy-commit-{}", uuid::Uuid::new_v4().simple());
    options.app_name = Some(app.clone());
    let writer = Client::with_options(options).unwrap();
    // A lost acknowledgement can leave the scanned page committed.
    admin
        .database("admin")
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": "alwaysOn",
            "data": {
                "failCommands": ["commitTransaction"], "appName": app,
                "errorLabels": ["UnknownTransactionCommitResult"],
                "writeConcernError": {"code": 64, "errmsg": "fixture uncertain result"},
            },
        })
        .await
        .unwrap();
    let outcome = fixture.advance_with(&writer).await;
    admin
        .database("admin")
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": "off"
        })
        .await
        .unwrap();
    assert!(matches!(outcome, Err(SandboxStoreError::Unavailable(_))));
    crate::store::test_visibility::majority_barrier(&admin, &fixture.name).await;
    let proofs = admin
        .database(&fixture.name)
        .collection::<Document>(legacy_answer::COLLECTION);
    let rows = proofs.find_one(doc! {}).await.unwrap().unwrap();
    let phase = rows.get_document("phase").unwrap();
    assert_eq!(phase.get_str("state").unwrap(), "suffix");
    assert_eq!(phase.get_i64("after").unwrap(), fixture.answer as i64);
    let (status, problem) = fixture.request(fixture.agent.owner.clone()).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(problem["code"], "answer_preparation_required");
    fixture.prepare().await;
    assert_eq!(proofs.count_documents(doc! {}).await.unwrap(), 1);
    let (status, list) = fixture.request(fixture.agent.owner.clone()).await;
    fixture.assert_one_reference(status, &list);
    fixture.cleanup().await;
}

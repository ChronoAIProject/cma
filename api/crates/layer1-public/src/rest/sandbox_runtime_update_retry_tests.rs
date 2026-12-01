use super::*;

#[tokio::test]
async fn failed_update_keeps_its_pin_and_only_offers_retry_after_rollback() {
    for status in [SandboxStatus::Rotating, SandboxStatus::Paused] {
        let mut f = fixture(3);
        let sandbox = failed_runtime_update_sandbox("sbx_update", status);
        f.store.create_sandbox(sandbox.clone()).await.unwrap();
        let service = SandboxRuntimeUpdateService::new(f.store.clone(), "runtime-v3".into());
        f.state = f.state.with_runtime_updates(Arc::new(service));
        let router = hierarchy_router(f.state);

        let (response_status, body) = json_response(
            &router,
            authenticated(Method::GET, "/api/v1/sandboxes/sbx_update", None, None),
        )
        .await;
        assert_eq!(response_status, StatusCode::OK);
        assert_eq!(body["status"], status.as_str());
        let update = &body["runtime_update"];
        let settled = status == SandboxStatus::Paused;
        let expected_retry = settled.then_some("runtime-v3");
        assert_eq!(update["target_version"], "runtime-v2");
        assert_eq!(update["latest_version"], "runtime-v3");
        assert_eq!(update["preserves_home"], true);
        assert_eq!(update["can_update"], settled);
        assert_eq!(update["retry_target_version"].as_str(), expected_retry);
        if settled {
            assert_eq!(update["state"], "failed");
            assert_eq!(update["failure"]["code"], "terminal_validation");
            let message = update["failure"]["message"].as_str().unwrap();
            assert!(message.contains("Retry the runtime update"));
            assert!(!message.contains("Synthetic provider refusal"));
            let (response_status, problem) = json_response(
                &router,
                authenticated(
                    Method::POST,
                    PATH,
                    Some(json!({"target_version": "runtime-v2"})),
                    Some("stale-retry"),
                ),
            )
            .await;
            assert_eq!(response_status, StatusCode::CONFLICT);
            assert_eq!(problem["code"], "runtime_update_target_changed");
        } else {
            assert_eq!(body["lifecycle"]["operation"]["phase"], "fencing_rollback");
            assert_eq!(body["lifecycle"]["result"]["continuing"], true);
        }
        assert_eq!(
            f.store.get_sandbox(&sandbox.id).await.unwrap(),
            Some(sandbox)
        );
    }
}

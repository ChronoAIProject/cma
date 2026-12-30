use super::*;

pub(super) async fn capacity_recovery(
    Path(agent_id): Path<String>,
    State(supervisor): State<Arc<Supervisor>>,
    Json(request): Json<CapacityRecoveryRequest>,
) -> Response {
    if request.target.agent_id != agent_id {
        return protocol_failure(
            StatusCode::CONFLICT,
            "capacity_recovery_identity",
            "capacity recovery request names another Agent",
            false,
        );
    }
    match supervisor.capacity_recovery(request).await {
        Ok(proof) => Json(proof).into_response(),
        Err(error) if error.code == "capacity_recovery_unsupported" => {
            protocol_failure(StatusCode::NOT_IMPLEMENTED, error.code, error.detail, false)
        }
        Err(error) => runtime_failure(error),
    }
}

#[cfg(test)]
mod tests {

    use cma_runtime_wire::agent_capacity_recovery::RetainedAgentTarget;
    use cma_runtime_wire::runtime::RuntimeHandle;

    use super::super::v4_tests::Fixture;
    use super::*;
    use cma_runtime_wire::agent::{AgentLaunch, AgentSlot};
    use serde_json::Value;
    use std::time::Duration;

    #[tokio::test]
    async fn disabled_recovery_endpoint_returns_typed_unsupported() {
        let (fixture, supervisor) = Fixture::new_with_supervisor().await;
        let agent_id = AgentSlot::new("agent");
        let home = fixture.runtime_config().agent_home(agent_id.as_str());
        let launch = AgentLaunch {
            operation_id: format!("agent:{}:open:v1", agent_id.as_str()),
            request_sha256: "c".repeat(64),
            agent_id,
            cwd: home.to_str().unwrap().into(),
            home: home.to_str().unwrap().into(),
            program: "/bin/cat".into(),
            args: Vec::new(),
            env: Default::default(),
        };
        let request = CapacityRecoveryRequest {
            operation_key: "recovery".into(),
            writer_fence: 1,
            challenge: "a".repeat(32),
            target: RetainedAgentTarget {
                sandbox_id: fixture.runtime.sandbox_id.clone(),
                agent_id: launch.agent_id.as_str().into(),
                runtime: RuntimeHandle::new("runtime"),
                boot_id: fixture.runtime.boot_id.clone(),
                provision_generation: fixture.runtime.generation,
                home_identity: fixture.runtime.home_identity.clone(),
                conversation_id: "conversation".into(),
                conversation_generation: 1,
                original_open_operation: launch.operation_id.clone(),
                original_open_sha256: launch.request_sha256.clone(),
                active_turn: None,
            },
        };
        request.validate().unwrap();
        let path = format!(
            "/runtime/agents/{}/capacity-recovery",
            launch.agent_id.as_str()
        );

        let malformed = CapacityRecoveryRequest {
            writer_fence: 0,
            ..request.clone()
        };
        let response = fixture.post(&path, &malformed, None).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let failure: Value = response.json().await.unwrap();
        assert_eq!(failure["code"], "capacity_recovery_identity");
        assert_eq!(failure["detail"], "capacity recovery request is invalid");

        fixture.bootstrap().await;
        std::fs::create_dir_all(&home).unwrap();
        // The raw bridge has no recovery observer, so a valid request reaches
        // the unsupported branch after passing the runtime and launch checks.
        let bridge = supervisor.start_bridge_for_test(launch).await.unwrap();
        assert!(!bridge.is_ended());
        let response = fixture.post(&path, &request, None).await;
        assert_eq!(response.status(), StatusCode::NOT_IMPLEMENTED);
        let failure: Value = response.json().await.unwrap();
        assert_eq!(failure["t"], "failure");
        assert_eq!(failure["code"], "capacity_recovery_unsupported");
        assert_eq!(failure["retryable"], false);

        bridge.seal_slot_ingress().await;
        tokio::time::timeout(Duration::from_secs(2), bridge.wait_reaped())
            .await
            .expect("fixture process must exit on EOF")
            .unwrap();
    }
}

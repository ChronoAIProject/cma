use super::*;

#[tokio::test]
async fn status_accept_extension_keeps_retained_runtime_request_and_response_compatible() {
    let request = crate::RuntimeStatusRequest {
        sandbox_id: "sandbox".into(),
        generation: 1,
        home_identity: "a".repeat(43),
    };
    let original = serde_json::json!({"t":"runtime_status", "sandbox_id":"sandbox", "generation":1,
        "home_identity":"a".repeat(43), "boot_id":"a".repeat(32), "installation_ready":true,
        "credential_ready":true, "restore_pending":false, "agent_processes":0});
    let mut negotiated = original.clone();
    negotiated["agent_resource_preparation"] = true.into();
    negotiated["agent_process_restart"] = true.into();
    for reply in [&original, &negotiated] {
        let (transport, provider, runtime) = transport_fixture(json_response(reply)).await;
        let response = transport
            .exchange(
                &RuntimeHandle::new("runtime-1"),
                RequestFrame::RuntimeStatus(request.clone()),
            )
            .await
            .unwrap();
        assert_eq!(serde_json::to_value(response).unwrap(), original);
        provider.await.unwrap();
        let received = request_text(runtime.await.unwrap());
        let (headers, body) = received.split_once("\r\n\r\n").unwrap();
        let accepted: Vec<_> = headers
            .lines()
            .filter_map(|line| line.split_once(':'))
            .filter(|(name, _)| name.eq_ignore_ascii_case("accept"))
            .flat_map(|(_, value)| value.split(',').map(str::trim))
            .collect();
        // Retained supervisors compare these media types literally, in any order.
        for media_type in [
            "application/vnd.chrono.cma.agent-resources-status+json",
            "application/vnd.chrono.cma.agent-process-restart-status.v1+json",
            "application/vnd.chrono.cma.agent-computer-status+json",
            "application/vnd.chrono.agent-skill-upgrade-status.v1+json",
            "application/vnd.chrono.cma.github-credential-route-status.v1+json",
            "application/vnd.chrono.cma.github-repository-scope-status.v1+json",
        ] {
            assert!(accepted.contains(&media_type), "missing {media_type}");
        }
        // The released v0.21.129 supervisor denies unknown request fields.
        // Keep its wire shape independent of the sender's current Rust type.
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(body).unwrap(),
            serde_json::json!({
                "t": "runtime_status", "sandbox_id": "sandbox",
                "generation": 1, "home_identity": "a".repeat(43)
            })
        );
    }
}

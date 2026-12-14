use super::*;

#[path = "link_native_close_effect_fixture.rs"]
mod close_effect;
use crate::config::RuntimeConfig;
use layer3_adapter::wire::v4::{
    ControlRequest, ControlResponse, CredentialPlan, MutationProvenance, RotateCredentialPayload,
    RotateCredentialReceipt, RuntimeIdentity,
};
use layer3_adapter::wire::{
    FencedRequest, AGENT_COMPUTER_STATUS_MEDIA_TYPE, AGENT_RESOURCES_STATUS_MEDIA_TYPE,
    AGENT_SKILL_UPGRADE_STATUS_MEDIA_TYPE, GITHUB_CREDENTIAL_ROUTE_STATUS_MEDIA_TYPE,
};
use layer3_adapter::RuntimeStatusRequest;

#[tokio::test]
async fn retained_status_extensions_are_negotiated_without_retired_capabilities() {
    let config = RuntimeConfig {
        home_identity: Some("a".repeat(43)),
        ..RuntimeConfig::for_test(root("resources-negotiation"))
    };
    std::fs::create_dir_all(&config.home).unwrap();
    let supervisor = Supervisor::new(
        config.clone(),
        crate::writer_fence::SupervisorBoundary::default(),
    )
    .unwrap();
    let request = RequestFrame::RuntimeStatus(RuntimeStatusRequest {
        sandbox_id: config.sandbox_id.clone(),
        generation: config.generation,
        home_identity: config.home_identity.clone().unwrap(),
    });
    let (address, server) = serve(supervisor).await;
    let client = reqwest::Client::new();
    let mut original = None;
    let combined =
        format!("{AGENT_RESOURCES_STATUS_MEDIA_TYPE}, {AGENT_COMPUTER_STATUS_MEDIA_TYPE}");
    let files_supported = crate::agent_attachment::supported(&config);
    for (accept, computer, upgrade) in [
        (None, false, false),
        (Some(AGENT_RESOURCES_STATUS_MEDIA_TYPE), false, false),
        (Some(AGENT_COMPUTER_STATUS_MEDIA_TYPE), true, false),
        (Some(combined.as_str()), true, false),
        (Some("application/json"), false, false),
        (Some(AGENT_SKILL_UPGRADE_STATUS_MEDIA_TYPE), false, true),
        (None, false, false),
    ] {
        let mut http = client
            .post(format!("http://{address}/runtime/control"))
            .json(&request);
        if let Some(accept) = accept {
            http = http.header(header::ACCEPT, accept);
        }
        let mut value: serde_json::Value = http.send().await.unwrap().json().await.unwrap();
        assert_eq!(value["t"], "runtime_status");
        for (capability, supported) in [
            ("agent_browser", computer),
            ("agent_skill_upgrade", upgrade),
            ("agent_filesystem", files_supported),
            ("agent_attachment_upload", files_supported),
        ] {
            assert_eq!(
                value.get(capability),
                supported.then_some(&serde_json::Value::Bool(true)),
                "unexpected {capability} for {accept:?}"
            );
        }
        assert!(value.get("agent_resource_preparation").is_none());
        assert!(value.get("agent_process_restart").is_none());
        let decoded: ResponseFrame = serde_json::from_value(value.clone()).unwrap();
        let ResponseFrame::RuntimeStatus(status) = decoded else {
            panic!("expected status")
        };
        assert_eq!(status.agent_browser, computer);
        assert_eq!(status.agent_skill_upgrade, upgrade);
        assert_eq!(status.agent_filesystem, files_supported);
        assert_eq!(status.agent_attachment_upload, files_supported);
        for capability in ["agent_browser", "agent_skill_upgrade"] {
            value.as_object_mut().unwrap().remove(capability);
        }
        if let Some(original) = &original {
            assert_eq!(&value, original);
        } else {
            original = Some(value);
        }
    }
    server.abort();
    let _ = server.await;
    for path in [&config.home, &config.state_root, &config.checkpoint_root] {
        let _ = std::fs::remove_dir_all(path);
    }
}

#[tokio::test]
async fn github_credential_route_status_requires_negotiation_and_a_configured_proxy() {
    for configured in [false, true] {
        let mut config = RuntimeConfig {
            home_identity: Some("a".repeat(43)),
            ..RuntimeConfig::for_test(root(if configured { "gh-status" } else { "gh-absent" }))
        };
        if configured {
            let platform = crate::config::ProxyConfig {
                bind: "127.0.0.1:0".parse().unwrap(),
                upstream: "https://provider.example".into(),
                role: "platform",
            };
            config.github_proxy = crate::github_proxy::configuration(
                &config.state_root,
                &mut config.process_env,
                Some(&platform),
            )
            .unwrap();
        }
        std::fs::create_dir_all(&config.home).unwrap();
        let supervisor = Supervisor::new(
            config.clone(),
            crate::writer_fence::SupervisorBoundary::default(),
        )
        .unwrap();
        let identity = RuntimeStatusRequest {
            sandbox_id: config.sandbox_id.clone(),
            generation: config.generation,
            home_identity: config.home_identity.clone().unwrap(),
        };
        let (address, server) = serve(supervisor).await;
        let client = reqwest::Client::new();
        for (accept, advertised) in [
            ("application/json", false),
            (GITHUB_CREDENTIAL_ROUTE_STATUS_MEDIA_TYPE, configured),
        ] {
            let frame: ResponseFrame = client
                .post(format!("http://{address}/runtime/control"))
                .header(header::ACCEPT, accept)
                .json(&RequestFrame::RuntimeStatus(identity.clone()))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            let ResponseFrame::RuntimeStatus(status) = frame else {
                panic!("expected runtime status");
            };
            status.validate_for(&identity).unwrap();
            assert_eq!(status.exact_github_credential_route, advertised);
            assert_eq!(
                serde_json::to_value(status)
                    .unwrap()
                    .get("exact_github_credential_route")
                    .is_some(),
                advertised
            );
        }
        server.abort();
        let _ = server.await;
        for path in [&config.home, &config.state_root, &config.checkpoint_root] {
            let _ = std::fs::remove_dir_all(path);
        }
    }
}

#[tokio::test]
async fn selected_credential_can_only_be_installed_by_the_negotiated_receiver() {
    let platform = crate::config::ProxyConfig {
        bind: "127.0.0.1:0".parse().unwrap(),
        upstream: "https://provider.example".into(),
        role: "platform",
    };
    let mut supervisors = Vec::new();
    let mut cleanup = Vec::new();
    let fixture_parent = std::env::temp_dir().canonicalize().unwrap();
    for name in ["g1", "g2"] {
        let home = fixture_parent.join(root(name).file_name().unwrap());
        let transfer = home.with_extension("transfer");
        std::fs::create_dir_all(&transfer).unwrap();
        let mut config = RuntimeConfig {
            home_identity: Some("a".repeat(43)),
            checkpoint_root: transfer.join("cma-checkpoints"),
            ..RuntimeConfig::for_test(home)
        };
        config
            .process_env
            .insert("TMPDIR".into(), transfer.to_str().unwrap().into());
        config.github_proxy = crate::github_proxy::configuration(
            &config.state_root,
            &mut config.process_env,
            Some(&platform),
        )
        .unwrap();
        std::fs::create_dir_all(&config.home).unwrap();
        std::fs::create_dir_all(&config.state_root).unwrap();
        cleanup.extend([config.home.clone(), config.state_root.clone(), transfer]);
        let supervisor =
            Supervisor::start(config, crate::writer_fence::SupervisorBoundary::default())
                .await
                .unwrap();
        prepare_test_installation(&supervisor, "install").await;
        supervisors.push(serve(supervisor).await);
    }
    let identity = RuntimeStatusRequest {
        sandbox_id: "sandbox-test".into(),
        generation: 1,
        home_identity: "a".repeat(43),
    };
    let client = reqwest::Client::new();
    let first = supervisors[0].0;
    let replacement = supervisors[1].0;
    let status: ResponseFrame = client
        .post(format!("http://{first}/runtime/control"))
        .header(header::ACCEPT, GITHUB_CREDENTIAL_ROUTE_STATUS_MEDIA_TYPE)
        .json(&RequestFrame::RuntimeStatus(identity.clone()))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let ResponseFrame::RuntimeStatus(status) = status else {
        panic!("expected runtime status");
    };
    assert!(status.installation_ready && status.exact_github_credential_route);
    let operation = "a".repeat(64);
    let request = ControlRequest::RotateCredential(FencedRequest::new_v4(
        1,
        RotateCredentialPayload {
            rt_op_id: operation.clone(),
            credential: CredentialPlan {
                github_public_only: false,
                value: RuntimeCredential::new("synthetic-selected-credential"),
                custody_generation: Some(1),
                github_route: Some(layer3_adapter::GithubCredentialRoute {
                    catalog_id: "github-catalog".into(),
                    service_id: "selected-connection".into(),
                    other_services: Vec::new(),
                    repository_scope: None,
                }),
            },
        },
        MutationProvenance {
            originating_fence: 1,
            runtime: RuntimeIdentity {
                sandbox_id: identity.sandbox_id.clone(),
                generation: identity.generation,
                home_identity: identity.home_identity.clone(),
                boot_id: status.boot_id,
            },
            workspace_id: None,
        },
    ));
    let rotate = |address| {
        client
            .post(format!("http://{address}/runtime/control"))
            .json(&request)
            .send()
    };
    let response = rotate(replacement).await.unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let failure: serde_json::Value = response.json().await.unwrap();
    assert_eq!(failure["code"], "runtime_mutation_identity");
    let replacement_status =
        exchange(&client, replacement, &RequestFrame::RuntimeStatus(identity)).await;
    assert!(
        matches!(replacement_status, ResponseFrame::RuntimeStatus(status) if !status.credential_ready)
    );

    let response = rotate(first).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.json::<ControlResponse>().await.unwrap(),
        ControlResponse::RotateCredential(layer3_adapter::wire::FencedReceipt::new(
            1,
            RotateCredentialReceipt {
                rt_op_id: operation,
                installed: true,
            },
        ))
    );
    for (_, server) in supervisors {
        server.abort();
        let _ = server.await;
    }
    for path in cleanup {
        let _ = std::fs::remove_dir_all(path);
    }
}

#[tokio::test]
async fn online_archive_routes_refuse_downloads_and_uploads() {
    let home = root("archive-route-removed");
    let supervisor = supervisor(home.clone());
    let (address, server) = serve(supervisor).await;
    let url = format!(
        "http://{address}/runtime/checkpoints/home-{}.cma",
        "a".repeat(64)
    );
    let client = reqwest::Client::new();

    for response in [
        client.get(&url).send().await.unwrap(),
        client
            .put(&url)
            .body("former upload body")
            .send()
            .await
            .unwrap(),
    ] {
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }
    let archive_root = home.with_extension("checkpoints");
    if archive_root.exists() {
        assert!(!std::fs::read_dir(&archive_root).unwrap().any(|entry| {
            let name = entry.unwrap().file_name();
            let name = name.to_string_lossy();
            name.starts_with(".upload-") || name.ends_with(".cma")
        }));
        std::fs::remove_dir_all(archive_root).unwrap();
    }
    server.abort();
    let _ = server.await;
    std::fs::remove_dir_all(home).unwrap();
}

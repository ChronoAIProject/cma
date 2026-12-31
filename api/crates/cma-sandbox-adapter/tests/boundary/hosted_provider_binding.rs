use cma_runtime_wire::agent::{AgentOpenRequest, AgentSlot, RuntimeOptions};
use cma_runtime_wire::runtime::{RuntimeCredential, RuntimeHandle};
use cma_runtime_wire::tool_proxy::{ToolProxyRequest, ToolProxyStatus, LOCAL_TOOL_PROXY_URL};
use cma_sandbox_adapter::hosted_provider_binding::{
    HostedToolOpenReceipt, ProviderToolBinding, ProviderToolBindingError,
};

fn request() -> AgentOpenRequest {
    AgentOpenRequest::new(
        "original-open",
        RuntimeOptions {
            model: Some("fixture-model".into()),
            home_directory: "/home/cma".into(),
            working_directory: "/home/cma/test".into(),
            slot: AgentSlot::new("agent-1"),
            ..RuntimeOptions::default()
        },
        Some("conversation".into()),
    )
}

fn proxy() -> ToolProxyRequest {
    ToolProxyRequest {
        sandbox_id: "sandbox-fixture".into(),
        generation: 7,
        endpoint: "https://issuer.example.test/mcp".into(),
        credential_generation: 5,
    }
}

fn receipt() -> HostedToolOpenReceipt {
    HostedToolOpenReceipt {
        boot_id: "b".repeat(32),
        conversation: "conversation".into(),
    }
}

fn binding() -> ProviderToolBinding {
    assert!(proxy().validate().is_ok());
    ProviderToolBinding::new(
        "a".repeat(64),
        RuntimeHandle::new("runtime"),
        request(),
        3,
        proxy(),
        Some(receipt()),
    )
    .ok()
    .unwrap()
}

#[test]
fn binding_constructor_preserves_refusal_order() {
    let mut changed_request = request();
    changed_request.options.isolated_agent = true;
    for (provenance, fence, request, retained) in [
        ("A".repeat(64), 3, request(), Some(receipt())),
        ("a".repeat(63), 3, request(), Some(receipt())),
        ("a".repeat(64), 0, request(), Some(receipt())),
        ("a".repeat(64), 3, changed_request, Some(receipt())),
        (
            "a".repeat(64),
            3,
            request(),
            Some(HostedToolOpenReceipt {
                boot_id: "b".repeat(32),
                conversation: " leading".into(),
            }),
        ),
        (
            "a".repeat(64),
            3,
            request(),
            Some(HostedToolOpenReceipt {
                boot_id: "F".repeat(32),
                conversation: "conversation".into(),
            }),
        ),
    ] {
        assert!(matches!(
            ProviderToolBinding::new(
                provenance,
                RuntimeHandle::new("runtime"),
                request,
                fence,
                proxy(),
                retained
            ),
            Err(ProviderToolBindingError::Authority),
        ));
    }
    assert!(matches!(
        ProviderToolBinding::new(
            "wrong".into(),
            RuntimeHandle::new("runtime"),
            request(),
            0,
            ToolProxyRequest {
                endpoint: "not-a-url".into(),
                ..proxy()
            },
            None
        ),
        Err(ProviderToolBindingError::Wire(_)),
    ));
}

#[test]
fn binding_rejoin_uses_the_exact_observed_boot_and_conversation() {
    let mut binding = binding();
    assert!(!binding.retained_for("conversation"));
    let incorrect = ToolProxyStatus {
        request: ToolProxyRequest {
            credential_generation: 6,
            ..proxy()
        },
        boot_id: "b".repeat(32),
    };
    assert!(binding.observe(incorrect).is_err());
    assert!(binding.observed().is_none());

    binding
        .observe(ToolProxyStatus {
            request: proxy(),
            boot_id: "c".repeat(32),
        })
        .unwrap();
    assert!(!binding.retained_for("conversation"));
    binding
        .observe(ToolProxyStatus {
            request: proxy(),
            boot_id: "b".repeat(32),
        })
        .unwrap();
    assert!(binding.retained_for("conversation"));
    assert!(!binding.retained_for("another-conversation"));
}

#[test]
fn binding_preserves_descriptor_and_clone_lengths() {
    let mut binding = binding();
    assert_eq!(binding.descriptor(), (LOCAL_TOOL_PROXY_URL, None));
    assert_eq!(&binding.clone_component_lengths()[13..], &[0; 6]);

    let relay_origin = "https://fixture.example.test/";
    let relay_endpoint = "https://fixture.example.test/api/v1/provider-tools";
    let token = format!("cma_pt_{}_{}", "a".repeat(64), "c".repeat(64));
    binding = binding
        .with_transport(relay_origin, RuntimeCredential::new(&token))
        .ok()
        .unwrap();
    binding
        .observe(ToolProxyStatus {
            request: proxy(),
            boot_id: "b".repeat(32),
        })
        .unwrap();
    let (endpoint, credential) = binding.descriptor();
    assert_eq!(endpoint, relay_endpoint);
    assert_eq!(credential.unwrap().expose(), token);
    assert!(binding.same_transport(&binding.clone()));
    let request = request();
    let proxy = proxy();
    assert_eq!(
        binding.clone_component_lengths(),
        [
            64,
            "runtime".len(),
            request.operation_id.len(),
            request.request_sha256.len(),
            "conversation".len(),
            "fixture-model".len(),
            "/home/cma/test".len(),
            "/home/cma".len(),
            "agent-1".len(),
            proxy.sandbox_id.len(),
            proxy.endpoint.len(),
            32,
            "conversation".len(),
            32,
            proxy.sandbox_id.len(),
            proxy.endpoint.len(),
            relay_origin.len(),
            relay_endpoint.len(),
            token.len(),
        ],
    );
}

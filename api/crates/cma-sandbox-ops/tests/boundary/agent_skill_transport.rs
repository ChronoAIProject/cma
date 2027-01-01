use std::sync::atomic::{AtomicUsize, Ordering};

use cma_sandbox_ops::agent_skills::{
    authority::OrnnCredentialRead, transport::OrnnTransport, AgentSkillResolutionError,
};
use cma_sandbox_ops::credential_material::{CredentialError, CredentialMaterial};
use layer2_core::profiles::{SkillRef, SkillSource};
use layer2_core::sandbox::ResolvedAgentSkill;
use layer2_core::{SandboxId, SkillId};

#[test]
fn canonical_transport_preserves_its_public_locator() {
    let origin = "https://platform.example";
    assert!(OrnnTransport::new("https://platform.example/path").is_err());
    let transport = OrnnTransport::new(origin).expect("the original canonical origin");
    let material = [ResolvedAgentSkill {
        source: SkillSource::Ornn,
        id: SkillId::new("component"),
        name: Some("Component".into()),
        version: "2.10".into(),
        archive_sha256: "b".repeat(64),
    }];
    let resolved = transport
        .runtime_skills(&material)
        .expect("immutable material");
    assert_eq!(resolved.len(), 1);
    assert_eq!(resolved[0].id, "component");
    assert_eq!(resolved[0].name.as_deref(), Some("Component"));
    assert_eq!(resolved[0].version.as_deref(), Some("2.10"));
    assert_eq!(resolved[0].archive_sha256, "b".repeat(64));
    assert_eq!(resolved[0].source_url,
        "https://platform.example/api/v1/proxy/s/ornn-api/api/v1/skills/component/versions/2.10/download");
}

struct Recorder(AtomicUsize);

#[async_trait::async_trait]
impl OrnnCredentialRead for Recorder {
    async fn read_material(
        &self,
        _sandbox: &SandboxId,
        _generation: u64,
    ) -> Result<Option<CredentialMaterial>, CredentialError> {
        self.0.fetch_add(1, Ordering::Relaxed);
        Ok(None)
    }
}

#[tokio::test]
async fn invalid_roster_returns_before_credential_effects() {
    let transport = OrnnTransport::new("https://platform.example").expect("canonical origin");
    let (sandbox, _) = super::runtime_authority_fixture();
    let reader = Recorder(AtomicUsize::new(0));
    let reference = |version: &str| SkillRef {
        source: SkillSource::Ornn,
        id: SkillId::new("component"),
        version: Some(version.to_owned()),
    };
    assert!(transport
        .resolve(Some(&reader), &sandbox, &[])
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        transport
            .resolve(
                Some(&reader),
                &sandbox,
                &[reference("1.0"), reference("1.1")]
            )
            .await,
        Err(AgentSkillResolutionError::Invalid(
            "skill reference 1: skill id duplicates another home entry".into(),
        )),
    );
    assert_eq!(reader.0.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn provider_connection_failure_keeps_request_index() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("https://{}", listener.local_addr().unwrap());
    let transport = OrnnTransport::new(&origin).expect("canonical loopback origin");
    let (sandbox, _) = super::runtime_authority_fixture();
    let reference = SkillRef {
        source: SkillSource::Ornn,
        id: SkillId::new("component"),
        version: Some("1.0".into()),
    };
    let socket = tokio::spawn(async move {
        let (connection, _) = listener.accept().await.unwrap();
        drop(connection);
    });
    assert_eq!(
        transport.resolve(None, &sandbox, &[reference]).await,
        Err(AgentSkillResolutionError::Unavailable(
            "skill reference 0: Ornn request failed".into(),
        )),
    );
    tokio::time::timeout(std::time::Duration::from_secs(1), socket)
        .await
        .expect("the selected lookup connected to the original provider")
        .unwrap();
}

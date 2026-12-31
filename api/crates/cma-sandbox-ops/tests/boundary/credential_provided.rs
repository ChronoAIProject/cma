use cma_auth::SecretValue;
use cma_sandbox_ops::credential_material::{CredentialCustodyError, CredentialMaterial};
use cma_sandbox_ops::credential_provided::{
    binding_material, provided_material, retain_supplied, SuppliedCredentialStore,
};
use layer2_core::profiles::{content_digest, AgentProvider, ProfileCapacityBounds};
use layer2_core::sandbox::binding::{map_profile, ProvidedCredential, ProviderBinding};
use layer2_core::sandbox::{SandboxCredentialAuthority, SandboxCredentialSource};
use layer2_core::{seconds_from_rfc3339, CoreError, SandboxId, ServiceId, SubjectId};
use std::sync::Mutex;

fn supplied() -> CredentialMaterial {
    CredentialMaterial {
        source: SandboxCredentialSource::Provided {
            key_sha256: "hash".into(),
        },
        sandbox_id: SandboxId("sandbox".into()),
        owner: SubjectId::new("owner"),
        authority: SandboxCredentialAuthority {
            generation: 1,
            provider_key_id: "provided-hash".into(),
            provider_state_version: 1,
            issued_at: "2026-01-01T00:00:00Z".into(),
            expires_at: String::new(),
            grant_fingerprint: "fingerprint".into(),
        },
        value: SecretValue::new("fixture".into()),
        github_route: None,
    }
}

struct Custody {
    write: Result<(), CredentialCustodyError>,
    read: Result<Option<CredentialMaterial>, CredentialCustodyError>,
    calls: Mutex<Vec<&'static str>>,
}

impl Custody {
    fn new(
        write: Result<(), CredentialCustodyError>,
        read: Result<Option<CredentialMaterial>, CredentialCustodyError>,
    ) -> Self {
        Self {
            write,
            read,
            calls: Mutex::new(Vec::new()),
        }
    }

    fn duplicate(read: Option<CredentialMaterial>) -> Self {
        Self::new(Err(CredentialCustodyError::Duplicate), Ok(read))
    }
}

#[async_trait::async_trait]
impl SuppliedCredentialStore for Custody {
    async fn insert(&self, material: CredentialMaterial) -> Result<(), CredentialCustodyError> {
        assert_eq!(material.sandbox_id.as_str(), "sandbox");
        assert_eq!(material.authority.generation, 1);
        self.calls.lock().unwrap().push("insert");
        self.write.clone()
    }

    async fn get(
        &self,
        sandbox_id: &SandboxId,
        generation: u64,
    ) -> Result<Option<CredentialMaterial>, CredentialCustodyError> {
        assert_eq!(sandbox_id.as_str(), "sandbox");
        assert_eq!(generation, 1);
        self.calls.lock().unwrap().push("read");
        self.read.clone()
    }
}

#[tokio::test]
async fn duplicate_supplied_key_requires_exact_durable_material() {
    retain_supplied(&Custody::duplicate(Some(supplied())), supplied())
        .await
        .unwrap();
    let mut foreign = supplied();
    foreign.sandbox_id = SandboxId("foreign".into());
    let mut owner = supplied();
    owner.owner = SubjectId::new("foreign");
    let mut source = supplied();
    source.source = SandboxCredentialSource::Managed;
    let mut hash = supplied();
    hash.source = SandboxCredentialSource::Provided {
        key_sha256: "changed".into(),
    };
    let mut scope = supplied();
    scope.authority.grant_fingerprint = "different".into();
    let mut value = supplied();
    value.value = SecretValue::new("different".into());
    for different in [foreign, owner, source, hash, scope, value] {
        assert!(matches!(
            retain_supplied(&Custody::duplicate(Some(different)), supplied()).await,
            Err(CoreError::InvalidState(message)) if message == "provided credential custody conflicts with this binding"
        ));
    }
    assert!(matches!(
        retain_supplied(&Custody::duplicate(None), supplied()).await,
        Err(CoreError::RuntimeUnavailable(message)) if message == "provided credential custody disappeared"
    ));
}

#[tokio::test]
async fn supplied_custody_reads_back_only_a_duplicate() {
    let stored = Custody::new(Ok(()), Ok(None));
    assert!(retain_supplied(&stored, supplied()).await.is_ok());
    assert_eq!(*stored.calls.lock().unwrap(), ["insert"]);

    for error in [
        CredentialCustodyError::Unavailable("unavailable response".into()),
        CredentialCustodyError::Corrupt("unusable response".into()),
    ] {
        let rejected = Custody::new(Err(error), Ok(Some(supplied())));
        assert!(matches!(
            retain_supplied(&rejected, supplied()).await,
            Err(CoreError::RuntimeUnavailable(message)) if message == "provided credential custody is unavailable"
        ));
        assert_eq!(*rejected.calls.lock().unwrap(), ["insert"]);
    }

    let duplicate = Custody::duplicate(Some(supplied()));
    assert!(retain_supplied(&duplicate, supplied()).await.is_ok());
    assert_eq!(*duplicate.calls.lock().unwrap(), ["insert", "read"]);

    let missing = Custody::duplicate(None);
    assert!(matches!(
        retain_supplied(&missing, supplied()).await,
        Err(CoreError::RuntimeUnavailable(message)) if message == "provided credential custody disappeared"
    ));
    assert_eq!(*missing.calls.lock().unwrap(), ["insert", "read"]);

    let failed = Custody::new(
        Err(CredentialCustodyError::Duplicate),
        Err(CredentialCustodyError::Unavailable("read response".into())),
    );
    assert!(matches!(
        retain_supplied(&failed, supplied()).await,
        Err(CoreError::RuntimeUnavailable(message)) if message == "provided credential custody is unavailable"
    ));
    assert_eq!(*failed.calls.lock().unwrap(), ["insert", "read"]);
}

#[test]
fn material_uses_exact_binding_and_supplied_authority() {
    let profile = serde_json::json!({
        "schema_version": 1,
        "metadata": {
            "name": "fixture-binding",
            "owner": {"kind": "human", "subject": "owner"},
            "provider": "registered"
        },
        "model": {
            "access": "managed", "service": AgentProvider::default().connection_services().managed,
            "api_type": "supported", "model": "test", "thinking_effort": "medium"
        },
        "permission": {"action_mode": "guarded"}, "context": {},
        "environment": {
            "size": {"cpu_cores": 1, "memory_gib": 2},
            "workspace": {"type": "directory", "name": "project"}
        }
    });
    let profile_digest = format!("sha256:{}", content_digest(&profile).unwrap());
    let plan = map_profile(
        profile,
        &profile_digest,
        AgentProvider::default(),
        "supported",
        ProfileCapacityBounds {
            min_cpu_millis: 250,
            max_cpu_millis: 8_000,
            min_memory_mib: 512,
            max_memory_mib: 16_384,
        },
    )
    .unwrap();
    let mut binding = ProviderBinding::new(
        "binding-fixture".into(),
        SubjectId::new("manager"),
        plan,
        "a".repeat(64),
        "2026-01-01T00:00:00Z".into(),
    )
    .unwrap();
    binding.tool_endpoint = Some("https://example.com/tools".into());
    let services = [
        ServiceId::new("scope-b"),
        ServiceId::new("scope-a"),
        ServiceId::new("scope-b"),
    ];
    let mut environment = binding.profile.environment.take().unwrap();
    environment.sandbox.service_scopes = services.to_vec();

    let invalid = ProvidedCredential::new("wrong-format".into()).unwrap();
    assert!(matches!(
        binding_material(&binding, &invalid),
        Err(CoreError::InvalidState(reason)) if reason == "missing binding environment"
    ));
    binding.profile.environment = Some(environment);
    assert!(matches!(
        binding_material(&binding, &invalid),
        Err(CoreError::InvalidRequest(reason)) if reason == "invalid supplied agent key"
    ));

    let key = ProvidedCredential::new("nyx_0000000000000000".into()).unwrap();
    let supplied_digest = "75f6f538988822baf4efb5373889d4cf0d9430673da4ff070b9fa2a931fdba75";
    let provided = provided_material(&binding.sandbox_id, &binding.owner, &services, &key).unwrap();
    assert_eq!(
        provided.source,
        SandboxCredentialSource::Provided {
            key_sha256: supplied_digest.into(),
        }
    );
    let bound = binding_material(&binding, &key).unwrap();
    assert_eq!(
        bound.source,
        SandboxCredentialSource::Binding {
            binding_id: "binding-fixture".into(),
            tool_endpoint: Some("https://example.com/tools".into()),
        }
    );
    for material in [provided, bound] {
        assert_eq!(material.sandbox_id, binding.sandbox_id);
        assert_eq!(material.owner.as_str(), "owner");
        assert_eq!(material.value.expose(), "nyx_0000000000000000");
        assert!(material.github_route.is_none());
        assert_eq!(material.authority.generation, 1);
        assert_eq!(material.authority.provider_state_version, 1);
        assert_eq!(
            material.authority.provider_key_id,
            format!("provided-{supplied_digest}"),
        );
        assert_eq!(
            material.authority.grant_fingerprint,
            "429ea4d20ec65262c84022c7ddec730ce19f7b1ca30b98c10a2851dda76e3bf9",
        );
        assert!(seconds_from_rfc3339(&material.authority.issued_at).is_some());
        assert_eq!(material.authority.expires_at, "");
    }
}

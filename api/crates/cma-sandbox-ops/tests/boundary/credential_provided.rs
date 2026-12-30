use cma_auth::SecretValue;
use cma_sandbox_ops::credential_material::{CredentialCustodyError, CredentialMaterial};
use cma_sandbox_ops::credential_provided::{retain_supplied, SuppliedCredentialStore};
use layer2_core::sandbox::{SandboxCredentialAuthority, SandboxCredentialSource};
use layer2_core::{CoreError, SandboxId, SubjectId};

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

struct Duplicate(Option<CredentialMaterial>);

#[async_trait::async_trait]
impl SuppliedCredentialStore for Duplicate {
    async fn insert(&self, material: CredentialMaterial) -> Result<(), CredentialCustodyError> {
        assert_eq!(material.sandbox_id.as_str(), "sandbox");
        assert_eq!(material.authority.generation, 1);
        Err(CredentialCustodyError::Duplicate)
    }

    async fn get(
        &self,
        sandbox_id: &SandboxId,
        generation: u64,
    ) -> Result<Option<CredentialMaterial>, CredentialCustodyError> {
        assert_eq!(sandbox_id.as_str(), "sandbox");
        assert_eq!(generation, 1);
        Ok(self.0.clone())
    }
}

#[tokio::test]
async fn duplicate_supplied_key_requires_exact_durable_material() {
    retain_supplied(&Duplicate(Some(supplied())), supplied())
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
            retain_supplied(&Duplicate(Some(different)), supplied()).await,
            Err(CoreError::InvalidState(message)) if message == "provided credential custody conflicts with this binding"
        ));
    }
    assert!(matches!(
        retain_supplied(&Duplicate(None), supplied()).await,
        Err(CoreError::RuntimeUnavailable(message)) if message == "provided credential custody disappeared"
    ));
}

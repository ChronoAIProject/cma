use cma_auth::SecretValue;
use cma_sandbox_ops::credential_material::{CredentialCustodyError, CredentialMaterial};
use cma_sandbox_ops::credential_provided::{retain_supplied, SuppliedCredentialStore};
use layer2_core::sandbox::{SandboxCredentialAuthority, SandboxCredentialSource};
use layer2_core::{CoreError, SandboxId, SubjectId};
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

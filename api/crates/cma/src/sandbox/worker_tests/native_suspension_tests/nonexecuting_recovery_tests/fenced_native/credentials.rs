use super::{FencedNativeFixture, RoutedCredentialProvider, Sandbox};
use crate::sandbox::credential::{CredentialMaterial, ManagedSandboxCredentials};
use layer2_core::sandbox::binding::ProvidedCredential;
use layer2_core::sandbox::SandboxCredentialSource;

impl FencedNativeFixture {
    pub(in crate::sandbox::worker_tests) async fn new_managed(commands: Vec<String>) -> Self {
        Self::new_managed_observed(commands, None).await
    }

    /// A managed-credential fixture whose own client's commands `events` observes.
    pub(in crate::sandbox::worker_tests) async fn new_managed_observed(
        commands: Vec<String>,
        events: Option<mongodb::event::EventHandler<mongodb::event::command::CommandEvent>>,
    ) -> Self {
        let mut fixture = Self::new_observed(commands, events).await;
        fixture.managed = Some(RoutedCredentialProvider::new(fixture.custody.clone()).await);
        fixture
    }

    pub(in crate::sandbox::worker_tests) fn managed_provider(&self) -> &RoutedCredentialProvider {
        self.managed
            .as_ref()
            .expect("fixture uses managed credentials")
    }

    pub(super) fn provided_material_for_create(
        &self,
        sandbox: &mut Sandbox,
    ) -> Option<CredentialMaterial> {
        if self.managed.is_none() {
            let key =
                ProvidedCredential::new(format!("nyx_{}", uuid::Uuid::new_v4().simple())).unwrap();
            sandbox.credential.source = SandboxCredentialSource::Provided {
                key_sha256: key.sha256(),
            };
            Some(
                ManagedSandboxCredentials::provided_material(
                    &sandbox.id,
                    &sandbox.owner,
                    &[],
                    &key,
                )
                .unwrap(),
            )
        } else {
            None
        }
    }
}

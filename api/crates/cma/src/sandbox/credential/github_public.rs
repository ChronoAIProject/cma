use layer2_core::sandbox::{Sandbox, SandboxCredentialSource};
use layer3_adapter::wire::v4::{CredentialPlan, RuntimeIdentity};
use layer3_adapter::{RuntimeCredential, RuntimeStatus};

use super::CredentialMaterial;

impl CredentialMaterial {
    pub(crate) fn runtime_plan(
        self,
        sandbox: &Sandbox,
        public_github_reads: bool,
        receiver: Option<(&RuntimeIdentity, &RuntimeStatus)>,
    ) -> CredentialPlan {
        let github_public_only = public_github_reads
            && receiver.is_some_and(|(identity, status)| compatible(identity, status))
            && self.proves_no_github_grant(sandbox);
        CredentialPlan {
            value: RuntimeCredential::new(self.value.expose()),
            custody_generation: Some(self.authority.generation),
            github_route: self.github_route,
            github_public_only,
        }
    }

    pub(crate) fn proves_no_github_grant(&self, sandbox: &Sandbox) -> bool {
        if self.github_route.is_some()
            || self.authority.generation == 0
            || !matches!(self.source, SandboxCredentialSource::Managed)
            || self.source != sandbox.credential.source
            || self.sandbox_id != sandbox.id
            || self.owner != sandbox.owner
            || sandbox.credential.selected_connection().is_some()
        {
            return false;
        }
        let reaches = sandbox.credential.effective_reaches();
        !reaches
            .iter()
            .any(|service| service.as_str() == crate::trigger::GITHUB_SERVICE)
            && layer2_core::profiles::content_digest(&reaches)
                .is_ok_and(|digest| digest == self.authority.grant_fingerprint)
    }
}

pub(crate) fn compatible(identity: &RuntimeIdentity, status: &RuntimeStatus) -> bool {
    status.github_public_only
        && status.sandbox_id == identity.sandbox_id
        && status.generation == identity.generation
        && status.home_identity == identity.home_identity
        && status.boot_id == identity.boot_id
}

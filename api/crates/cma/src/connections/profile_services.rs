use cma_connections::ConnectionServiceProfile;
use layer2_core::{profiles::SandboxProfileContent, ServiceId};

struct SandboxProfileServices(SandboxProfileContent);

// formal: no decision — Carry the immutable profile behind the Connections interface.
pub(super) fn connection_service_profile(
    profile: SandboxProfileContent,
) -> Box<dyn ConnectionServiceProfile> {
    Box::new(SandboxProfileServices(profile))
}

impl ConnectionServiceProfile for SandboxProfileServices {
    // formal: no decision — Apply the original profile model to the supplied baseline and pass its grants through unchanged.
    fn services_for_baseline(&self, baseline: &[ServiceId]) -> Vec<ServiceId> {
        self.0
            .connection_services_for_grants(&self.0.credential_services(baseline))
    }

    // formal: no decision — Forward the exact retained or selected grants to the profile model.
    fn services_for_grants(&self, grants: &[ServiceId]) -> Vec<ServiceId> {
        self.0.connection_services_for_grants(grants)
    }
}

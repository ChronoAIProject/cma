use cma_types::{SandboxProfileId, ServiceId, SubjectId};
use layer2_core::profiles::ProfileVisibility;

use super::ConnectionError;

/// The current catalog facts used to decide whether a profile target is visible.
pub struct ConnectionProfileFacts {
    pub id: SandboxProfileId,
    pub owner: SubjectId,
    pub visibility: ProfileVisibility,
    pub retired: bool,
}

/// Evaluate the connection requirements of an exact retained profile.
pub trait ConnectionServiceProfile: Send + Sync {
    /// Requirements for a new Sandbox using the current baseline.
    fn services_for_baseline(&self, baseline: &[ServiceId]) -> Vec<ServiceId>;

    /// Requirements for an existing Sandbox using its retained grants.
    fn services_for_grants(&self, grants: &[ServiceId]) -> Vec<ServiceId>;
}

#[async_trait::async_trait]
pub trait ConnectionProfileLookup: Send + Sync {
    async fn profile(
        &self,
        id: &SandboxProfileId,
    ) -> Result<Option<ConnectionProfileFacts>, ConnectionError>;

    /// Read the requested immutable revision. A missing revision returns `None`.
    async fn revision(
        &self,
        id: &SandboxProfileId,
        revision: u32,
    ) -> Result<Option<Box<dyn ConnectionServiceProfile>>, ConnectionError>;
}

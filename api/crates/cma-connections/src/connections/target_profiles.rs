use cma_types::{SandboxProfileId, SubjectId};
use layer2_core::profiles::{ProfileVisibility, SandboxProfileContent};

use super::ConnectionError;

/// The current catalog facts used to decide whether a profile target is visible.
pub struct ConnectionProfileFacts {
    pub id: SandboxProfileId,
    pub owner: SubjectId,
    pub visibility: ProfileVisibility,
    pub retired: bool,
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
    ) -> Result<Option<SandboxProfileContent>, ConnectionError>;
}

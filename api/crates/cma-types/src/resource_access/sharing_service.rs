#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sharing_service_spec.rs");
use super::{ResourceSelector, ResourceTarget};

impl ResourceSelector {
    // Rule — Target conversion retains both the resource kind and identifier.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures selected_target(self, r)))]
    pub fn target(&self) -> ResourceTarget {
        match self {
            Self::Agent { agent_id } => ResourceTarget::Agent {
                agent_id: agent_id.clone(),
            },
            Self::Sandbox { sandbox_id } => ResourceTarget::Sandbox {
                sandbox_id: sandbox_id.clone(),
            },
        }
    }
}

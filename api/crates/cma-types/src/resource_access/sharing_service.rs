use super::{ResourceSelector, ResourceTarget};

impl ResourceSelector {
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

use crate::{resource_access::AgentShareAudience, SubjectId};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ShareAudience {
    Public,
    Organization { organization_id: String },
    Users { subjects: Vec<String> },
}
impl From<ShareAudience> for AgentShareAudience {
    fn from(value: ShareAudience) -> Self {
        match value {
            ShareAudience::Public => Self::Public,
            ShareAudience::Organization { organization_id } => Self::Organization {
                organization_id: SubjectId::new(organization_id),
            },
            ShareAudience::Users { subjects } => Self::Users {
                subjects: subjects.into_iter().map(SubjectId::new).collect(),
            },
        }
    }
}
impl From<AgentShareAudience> for ShareAudience {
    fn from(value: AgentShareAudience) -> Self {
        match value {
            AgentShareAudience::Public => Self::Public,
            AgentShareAudience::Organization { organization_id } => Self::Organization {
                organization_id: organization_id.to_string(),
            },
            AgentShareAudience::Users { subjects } => Self::Users {
                subjects: subjects.into_iter().map(|s| s.to_string()).collect(),
            },
        }
    }
}

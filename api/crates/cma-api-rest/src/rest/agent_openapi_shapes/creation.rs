use serde::Deserialize;
use utoipa::ToSchema;

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct AgentProfileReferenceBody {
    pub(crate) id: String,
    pub(crate) revision: u32,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct CreateAgentRequest {
    pub(crate) agent_profile: AgentProfileReferenceBody,
    /// 1 to 64 Unicode characters, with no leading or trailing whitespace and no control characters.
    #[schema(min_length = 1, max_length = 64)]
    #[serde(default)]
    pub(crate) title: Option<String>,
    #[serde(default)]
    pub(crate) first_message: Option<String>,
}

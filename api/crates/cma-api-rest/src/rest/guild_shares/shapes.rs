//! Wire shapes of Guild shares. The owner is always the caller and is not repeated.
use layer2_core::guild_shares::{GuildShare, GuildShareState};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum GuildShareStateView {
    Active,
    Cancelled,
    /// Final. The share id never serves another Agent.
    Closed,
}

/// One continuing Agent shared with one Guild workspace under a lasting id.
#[derive(Serialize, ToSchema)]
pub(crate) struct GuildShareView {
    share_id: String,
    guild_workspace_id: String,
    current_agent_id: String,
    /// Every Agent that has served this share, oldest first. The last is current.
    agent_lineage: Vec<String>,
    state: GuildShareStateView,
    /// Advances on every change. Send it back as `expected_version`.
    mapping_version: u64,
    created_at: String,
    updated_at: String,
}

impl From<GuildShare> for GuildShareView {
    fn from(share: GuildShare) -> Self {
        Self {
            share_id: share.share_id.0,
            guild_workspace_id: share.guild_workspace_id,
            current_agent_id: share.current_agent_id.0,
            agent_lineage: share
                .agent_lineage
                .into_iter()
                .map(|agent| agent.0)
                .collect(),
            state: match share.state {
                GuildShareState::Active => GuildShareStateView::Active,
                GuildShareState::Cancelled => GuildShareStateView::Cancelled,
                GuildShareState::Closed => GuildShareStateView::Closed,
            },
            mapping_version: share.mapping_version,
            created_at: share.created_at,
            updated_at: share.updated_at,
        }
    }
}

#[derive(Serialize, ToSchema)]
pub(crate) struct GuildSharePage {
    pub(super) items: Vec<GuildShareView>,
    /// Pass as `cursor` to read the next page. Null once a page is not full.
    #[schema(required = true)]
    pub(super) next: Option<String>,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct CreateGuildShareRequest {
    pub(super) guild_workspace_id: String,
    pub(super) agent_id: String,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct GuildShareVersionRequest {
    pub(super) expected_version: u64,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReplaceGuildShareAgentRequest {
    pub(super) expected_version: u64,
    /// The owner's Agent that continues the shared one.
    pub(super) agent_id: String,
}

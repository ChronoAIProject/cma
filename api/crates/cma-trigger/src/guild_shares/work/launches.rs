//! What the rounds that carry a workspace's work need of the Agent's side:
//! judging whether a share would start work, putting work to its Agent,
//! reading how it came out, and stopping it.
use crate::guild_shares::{
    launch::{
        GuildLaunchOutcome, GuildLaunchReadiness, GuildLaunchService, GuildLaunchStartError,
        GuildLaunchStopReason, GuildLaunchUse,
    },
    GuildShareId,
};
use async_trait::async_trait;

/// Each call is the launch service's own of the same name, and means what
/// it means there.
#[async_trait]
pub trait GuildWorkLaunches: Send + Sync {
    async fn permits_question(
        &self,
        record: &GuildLaunchUse,
        workspace: &str,
    ) -> Result<bool, crate::guild_shares::GuildShareError>;
    async fn ready(
        &self,
        share_id: &GuildShareId,
        guild_workspace_id: &str,
    ) -> Result<GuildLaunchReadiness, GuildLaunchStartError>;
    async fn admit_run(
        &self,
        share_id: &GuildShareId,
        guild_workspace_id: &str,
        use_key: &str,
        text: &str,
    ) -> Result<GuildLaunchUse, GuildLaunchStartError>;
    async fn outcome(
        &self,
        share_id: &GuildShareId,
        use_key: &str,
    ) -> Result<Option<GuildLaunchOutcome>, GuildLaunchStartError>;
    async fn decline(
        &self,
        share_id: &GuildShareId,
        use_key: &str,
        refusal: &'static str,
    ) -> Result<GuildLaunchUse, GuildLaunchStartError>;
    /// Asks for the work under `use_key` to be stopped. The rounds that
    /// end launches act on it, and the record says when it has stopped.
    async fn request_stop(
        &self,
        share_id: &GuildShareId,
        use_key: &str,
        reason: GuildLaunchStopReason,
    ) -> Result<(), GuildLaunchStartError>;
}

#[async_trait]
impl GuildWorkLaunches for GuildLaunchService {
    async fn permits_question(
        &self,
        record: &GuildLaunchUse,
        workspace: &str,
    ) -> Result<bool, crate::guild_shares::GuildShareError> {
        self.question_granted(record, workspace).await
    }
    async fn ready(
        &self,
        share_id: &GuildShareId,
        guild_workspace_id: &str,
    ) -> Result<GuildLaunchReadiness, GuildLaunchStartError> {
        GuildLaunchService::ready(self, share_id, guild_workspace_id).await
    }

    async fn admit_run(
        &self,
        share_id: &GuildShareId,
        guild_workspace_id: &str,
        use_key: &str,
        text: &str,
    ) -> Result<GuildLaunchUse, GuildLaunchStartError> {
        GuildLaunchService::admit_run(self, share_id, guild_workspace_id, use_key, text).await
    }

    async fn outcome(
        &self,
        share_id: &GuildShareId,
        use_key: &str,
    ) -> Result<Option<GuildLaunchOutcome>, GuildLaunchStartError> {
        GuildLaunchService::outcome(self, share_id, use_key).await
    }

    async fn decline(
        &self,
        share_id: &GuildShareId,
        use_key: &str,
        refusal: &'static str,
    ) -> Result<GuildLaunchUse, GuildLaunchStartError> {
        GuildLaunchService::decline(self, share_id, use_key, refusal).await
    }

    async fn request_stop(
        &self,
        share_id: &GuildShareId,
        use_key: &str,
        reason: GuildLaunchStopReason,
    ) -> Result<(), GuildLaunchStartError> {
        let asked = GuildLaunchService::request_stop(self, share_id, use_key, reason);
        asked.await.map(|_| ())
    }
}

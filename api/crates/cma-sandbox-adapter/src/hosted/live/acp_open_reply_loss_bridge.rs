use cma_sandbox_adapter::hosted_acp_open_reply_loss::{
    completed_open_allows_claim, open_reply_loss_digest, open_reply_loss_from_claim, OpenReplyLoss,
};

use super::acp::Bridge;
use super::acp_open_completion::{binding_digest_with_policy, HostedOpenCompletionProtocol};
use crate::ingress_budget::diagnostic::text;
use crate::AdapterError;

/// Operator-supplied one-shot claim for a disposable staging Sandbox.
/// A claim must be shared across Agent Manager replicas.
#[async_trait::async_trait]
pub trait HostedOpenReplyLoss: Send + Sync {
    async fn claim(&self) -> bool;
}

impl Bridge {
    // formal: blocked — Apply the original one-shot claim after verified completion. | ACP proof read, shared claim and tracing | Keep digest failure before reads, then run the claim only on the checked completed proof. | hosted::acp::tests::open_completion_tests::open_reply_loss_requires_proof_and_preserves_adoption_and_other_opens
    pub(super) async fn drop_proven_open_reply(
        &self,
        claim: &dyn HostedOpenReplyLoss,
        protocol: HostedOpenCompletionProtocol,
        conversation: &str,
        cwd: &str,
        tool_servers: &[serde_json::Value],
    ) -> crate::Result<()> {
        // The reply has reached this attachment, but its identity has not been
        // published to the worker. Leave the native bridge and its proof intact.
        let Some(digest) = open_reply_loss_digest(binding_digest_with_policy(
            cwd,
            tool_servers,
            self.ingress.as_ref(),
        )) else {
            return Ok(());
        };
        let completion = self
            .read_open_completion(protocol, conversation, &digest)
            .await;
        if !completed_open_allows_claim(completion) {
            tracing::warn!("staging ACP open reply retained because completion was unproved");
            return Ok(());
        }
        match open_reply_loss_from_claim(claim.claim().await) {
            OpenReplyLoss::Drop => {
                tracing::info!(
                    agent_correlation_digest = %self.agent_correlation_digest,
                    "staging ACP open reply dropped after proven completion"
                );
                Err(AdapterError::Unavailable(text(
                    "staging ACP open reply dropped",
                )))
            }
            OpenReplyLoss::Keep => Ok(()),
        }
    }
}

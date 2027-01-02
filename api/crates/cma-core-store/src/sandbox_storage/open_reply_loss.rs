use crate::CoreStore;
use layer3_adapter::hosted::HostedOpenReplyLoss;
use mongodb::bson::{doc, Document};
use mongodb::Collection;
use std::time::Duration;

pub mod rules;

use rules::{open_reply_claim_answer, open_reply_claim_plan, ClaimAcknowledgement, ClaimResponse};

// formal: core — Render the exact Sandbox claim predicate, marker and timeout. | sandbox_storage::open_reply_loss::rules::open_reply_claim_plan
pub fn claim_documents(sandbox: &str) -> (Document, Document, Duration) {
    let plan = open_reply_claim_plan(sandbox);
    (
        doc! {
            (plan.sandbox.0): plan.sandbox.1,
            (plan.status.0): plan.status.1,
            (plan.absent.0): { (plan.absent.1): plan.absent.2 },
        },
        doc! { (plan.update.0): { (plan.update.1): plan.update.2 } },
        Duration::from_secs(plan.timeout_seconds),
    )
}

pub struct OpenReplyLossClaim {
    sandboxes: Collection<Document>,
    sandbox_id: String,
}

impl CoreStore {
    // formal: blocked — Retain the owned Sandbox collection and exact caller ID. | MongoDB collection handle | No choice here. Decided by sandbox_storage::open_reply_loss::rules::open_reply_claim_plan when the claim is sent. | open_reply_loss::an_unanswered_claim_is_not_confirmed
    pub fn open_reply_loss_claim(&self, sandbox_id: String) -> OpenReplyLossClaim {
        OpenReplyLossClaim {
            sandboxes: self.sandboxes(),
            sandbox_id,
        }
    }
}

impl OpenReplyLossClaim {
    // formal: core — Report exactly one confirmed modification and preserve the warning for unconfirmed claims. | MongoDB driver and tokio clock | A failed and a late answer each keep their own name. | sandbox_storage::open_reply_loss::rules::open_reply_claim_answer
    async fn claim_once(&self) -> bool {
        // The Sandbox document keeps the one-shot marker across worker takeovers.
        let (filter, marker, timeout) = claim_documents(&self.sandbox_id);
        let update = self.sandboxes.update_one(filter, marker);
        let response = match tokio::time::timeout(timeout, update).await {
            Ok(Ok(result)) => ClaimResponse::Modified(result.modified_count),
            Ok(Err(_)) => ClaimResponse::Failed,
            Err(_) => ClaimResponse::TimedOut,
        };
        match open_reply_claim_answer(response) {
            ClaimAcknowledgement::Claimed => true,
            ClaimAcknowledgement::Unchanged => false,
            ClaimAcknowledgement::Unconfirmed => {
                tracing::warn!(
                    ?response,
                    "staging ACP open reply retained because its one-shot claim was unconfirmed"
                );
                false
            }
        }
    }
}

#[async_trait::async_trait]
impl HostedOpenReplyLoss for OpenReplyLossClaim {
    // formal: blocked — Forward to the single claim of this Sandbox. | async trait | No choice here. Decided by sandbox_storage::open_reply_loss::rules::open_reply_claim_answer. | open_reply_loss::the_adapter_port_reports_one_confirmed_claim
    async fn claim(&self) -> bool {
        self.claim_once().await
    }
}

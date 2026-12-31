use crate::CoreStore;
use layer3_adapter::hosted::HostedOpenReplyLoss;
use mongodb::bson::{doc, Document};
use mongodb::Collection;
use std::time::Duration;

pub mod rules;

use rules::{open_reply_claim_ack, open_reply_claim_plan, ClaimAcknowledgement};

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
    // formal: no decision — Retain the owned Sandbox collection and exact caller ID.
    pub fn open_reply_loss_claim(&self, sandbox_id: String) -> OpenReplyLossClaim {
        OpenReplyLossClaim {
            sandboxes: self.sandboxes(),
            sandbox_id,
        }
    }
}

#[async_trait::async_trait]
impl HostedOpenReplyLoss for OpenReplyLossClaim {
    // formal: core — Report exactly one confirmed modification and preserve the warning for unconfirmed claims. | sandbox_storage::open_reply_loss::rules::open_reply_claim_ack
    async fn claim(&self) -> bool {
        // The Sandbox document keeps the one-shot marker across worker takeovers.
        let (filter, marker, timeout) = claim_documents(&self.sandbox_id);
        let update = self.sandboxes.update_one(filter, marker);
        let response = tokio::time::timeout(timeout, update).await;
        let modified = response
            .ok()
            .and_then(Result::ok)
            .map(|result| result.modified_count);
        match open_reply_claim_ack(modified) {
            ClaimAcknowledgement::Claimed => true,
            ClaimAcknowledgement::Unchanged => false,
            ClaimAcknowledgement::Unconfirmed => {
                tracing::warn!(
                    "staging ACP open reply retained because its one-shot claim was unconfirmed"
                );
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rules::CLAIMED_FIELD;

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn open_reply_loss_claim_is_atomic_across_clients_and_scoped_to_an_active_sandbox() {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
        let database = format!("cma_open_reply_loss_{}", uuid::Uuid::new_v4().simple());
        let first = mongodb::Client::with_uri_str(&uri).await.unwrap();
        let second = mongodb::Client::with_uri_str(&uri).await.unwrap();
        let rows =
            |client: &mongodb::Client| CoreStore::new(client.database(&database)).sandboxes();
        let one = OpenReplyLossClaim {
            sandboxes: rows(&first),
            sandbox_id: "target".into(),
        };
        let other = OpenReplyLossClaim {
            sandboxes: rows(&second),
            sandbox_id: "target".into(),
        };
        assert!(!one.claim().await);
        one.sandboxes
            .insert_many([
                doc! {"_id": "target", "status": "paused"},
                doc! {"_id": "untargeted", "status": "active"},
            ])
            .await
            .unwrap();
        assert!(!one.claim().await);
        one.sandboxes
            .update_one(doc! {"_id": "target"}, doc! {"$set": {"status": "active"}})
            .await
            .unwrap();

        let (one_won, other_won) = tokio::join!(one.claim(), other.claim());
        assert_ne!(one_won, other_won);
        assert!(!one.claim().await);
        assert!(!other.claim().await);
        let target = one
            .sandboxes
            .find_one(doc! {"_id": "target"})
            .await
            .unwrap()
            .unwrap();
        let untargeted = one
            .sandboxes
            .find_one(doc! {"_id": "untargeted"})
            .await
            .unwrap()
            .unwrap();
        assert!(target.get_bool(CLAIMED_FIELD).unwrap());
        assert!(!untargeted.contains_key(CLAIMED_FIELD));
        first.database(&database).drop().await.unwrap();
    }
}

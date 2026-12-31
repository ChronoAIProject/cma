use cma_core_store::sandbox_storage::open_reply_loss::{
    claim_documents,
    rules::{open_reply_claim_ack, ClaimAcknowledgement},
};
use mongodb::bson::doc;
use std::time::Duration;

#[test]
fn claim_uses_the_original_bson_guard_and_timeout() {
    let (filter, update, timeout) = claim_documents("sbx-example");
    assert_eq!(
        filter,
        doc! {
            "_id": "sbx-example",
            "status": "active",
            "staging_open_reply_loss_claimed": { "$exists": false },
        }
    );
    assert_eq!(
        update,
        doc! { "$set": { "staging_open_reply_loss_claimed": true } }
    );
    assert_eq!(timeout, Duration::from_secs(2));
    assert_eq!(
        claim_documents("sbx-other").0.get_str("_id").unwrap(),
        "sbx-other"
    );
}

#[test]
fn claim_accepts_only_one_confirmed_modification() {
    assert_eq!(open_reply_claim_ack(Some(1)), ClaimAcknowledgement::Claimed);
    assert_eq!(
        open_reply_claim_ack(Some(0)),
        ClaimAcknowledgement::Unchanged
    );
    assert_eq!(
        open_reply_claim_ack(Some(2)),
        ClaimAcknowledgement::Unchanged
    );
    assert_eq!(
        open_reply_claim_ack(Some(u64::MAX)),
        ClaimAcknowledgement::Unchanged
    );
    assert_eq!(
        open_reply_claim_ack(None),
        ClaimAcknowledgement::Unconfirmed
    );
}

#[tokio::test]
async fn an_unanswered_claim_is_not_confirmed() {
    use layer3_adapter::hosted::HostedOpenReplyLoss;

    let store = super::sandbox_records::silent_store().await;
    let claim = store.open_reply_loss_claim("sbx-example".into());
    assert!(!claim.claim().await);
}

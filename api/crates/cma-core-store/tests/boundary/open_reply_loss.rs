use cma_core_store::sandbox_storage::open_reply_loss::{
    claim_documents,
    rules::{open_reply_claim_ack, open_reply_claim_answer, ClaimAcknowledgement, ClaimResponse},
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
async fn a_failed_claim_is_not_an_unchanged_row() {
    use cma_core_store::CoreStore;
    use layer3_adapter::hosted::HostedOpenReplyLoss;

    for (response, answer) in [
        (ClaimResponse::Modified(1), ClaimAcknowledgement::Claimed),
        (ClaimResponse::Modified(0), ClaimAcknowledgement::Unchanged),
        (ClaimResponse::Failed, ClaimAcknowledgement::Unconfirmed),
        (ClaimResponse::TimedOut, ClaimAcknowledgement::Unconfirmed),
    ] {
        assert_eq!(open_reply_claim_answer(response), answer);
    }
    let refused = doc! {"ok": 0, "code": 8000, "codeName": "AtlasError", "errmsg": "refused"};
    let peer = super::mongo_peer::Peer::start([refused]).await;
    let store = CoreStore::new(peer.client.database("peer"));
    let claim = store.open_reply_loss_claim("sbx-example".into());
    assert!(!claim.claim().await);
    assert_eq!(peer.commands().len(), 1);
}

#[tokio::test]
async fn an_unanswered_claim_is_not_confirmed() {
    use layer3_adapter::hosted::HostedOpenReplyLoss;

    let store = super::sandbox_records::silent_store().await;
    let claim = store.open_reply_loss_claim("sbx-example".into());
    assert!(!claim.claim().await);
}

#[tokio::test]
async fn the_adapter_port_reports_one_confirmed_claim() {
    use cma_core_store::CoreStore;
    use layer3_adapter::hosted::HostedOpenReplyLoss;

    let peer = super::mongo_peer::Peer::start([
        doc! {"ok": 1, "n": 1, "nModified": 1},
        doc! {"ok": 1, "n": 0, "nModified": 0},
    ])
    .await;
    let store = CoreStore::new(peer.client.database("peer"));
    let port: Box<dyn HostedOpenReplyLoss> =
        Box::new(store.open_reply_loss_claim("sbx-example".into()));
    assert!(port.claim().await);
    assert!(!port.claim().await);
    let (filter, change, _) = claim_documents("sbx-example");
    let commands = peer.commands();
    assert_eq!(commands.len(), 2);
    for command in commands {
        let update = command.get_array("updates").unwrap()[0]
            .as_document()
            .unwrap();
        assert_eq!(update.get_document("q").unwrap(), &filter);
        assert_eq!(update.get_document("u").unwrap(), &change);
    }
}

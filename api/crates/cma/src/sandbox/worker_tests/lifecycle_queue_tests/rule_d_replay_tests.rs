use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::store::MongoSandboxStore;
use layer2_core::AgentId;
use mongodb::bson::{doc, Document};

pub(super) async fn assert_single_retained_publication(
    store: &MongoSandboxStore,
    database: &mongodb::Database,
    ctx: &OperationContext,
    segmented_agent: &AgentId,
    (dispatch_sha256, receipt_sha256): (String, String),
) {
    let parents = database.collection::<Document>("sandboxes");
    let agents = database.collection::<Document>("agents");
    let publications = database.collection::<Document>("agent_log_publications");
    let parent_filter = doc! {"_id": ctx.sandbox_id.as_str()};
    let agent_filter = doc! {"_id": segmented_agent.as_str()};
    let publication_filter = doc! {
        "agent_id": segmented_agent.as_str(),
        "publication_key": ctx.lease.effect_keys(segmented_agent.as_str())
            .supervisor_operation_key("revive.publish_agent").as_str(),
    };
    let parent = parents
        .find_one(parent_filter.clone())
        .await
        .unwrap()
        .unwrap();
    let child = agents
        .find_one(agent_filter.clone())
        .await
        .unwrap()
        .unwrap();
    let terminal = parent.get_document("op_terminal_result").unwrap();
    assert_eq!(
        terminal.get_i64("op_fence").unwrap(),
        i64::try_from(ctx.lease.op_fence).unwrap()
    );
    assert_eq!(terminal.get_str("sha256").unwrap().len(), 64);
    assert_eq!(
        parent.get_str("op_revive_receipt_sha256").unwrap(),
        receipt_sha256
    );
    assert_eq!(
        publications
            .count_documents(publication_filter.clone())
            .await
            .unwrap(),
        1
    );
    let publication = publications
        .find_one(publication_filter.clone())
        .await
        .unwrap()
        .unwrap();

    assert_eq!(
        store
            .publish_retained_revive(ctx, &dispatch_sha256, &receipt_sha256, None, |_| {
                panic!("an exact terminal receipt must replay without republishing its children")
            })
            .await
            .unwrap(),
        Confirmed::Replayed(())
    );
    for (dispatch, receipt) in [
        ("other-dispatch", receipt_sha256.as_str()),
        (dispatch_sha256.as_str(), "other-receipt"),
    ] {
        assert_eq!(
            store
                .publish_retained_revive(ctx, dispatch, receipt, None, |_| {
                    panic!("a mismatched terminal receipt must not republish its children")
                })
                .await
                .unwrap(),
            Confirmed::Superseded,
        );
    }
    for (malformed, restored) in [
        (
            doc! {"op_revive_dispatch.payload_sha256": [&dispatch_sha256]},
            doc! {"op_revive_dispatch.payload_sha256": &dispatch_sha256},
        ),
        (
            doc! {"op_revive_receipt_sha256": [&receipt_sha256]},
            doc! {"op_revive_receipt_sha256": &receipt_sha256},
        ),
    ] {
        parents
            .update_one(parent_filter.clone(), doc! {"$set": malformed})
            .await
            .unwrap();
        assert_eq!(
            store
                .publish_retained_revive(ctx, &dispatch_sha256, &receipt_sha256, None, |_| {
                    panic!("an array-valued terminal receipt must not republish its children")
                })
                .await
                .unwrap(),
            Confirmed::Superseded,
        );
        parents
            .update_one(parent_filter.clone(), doc! {"$set": restored})
            .await
            .unwrap();
    }
    assert_eq!(parents.find_one(parent_filter).await.unwrap(), Some(parent));
    assert_eq!(agents.find_one(agent_filter).await.unwrap(), Some(child));
    assert_eq!(
        publications
            .count_documents(publication_filter.clone())
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        publications.find_one(publication_filter).await.unwrap(),
        Some(publication)
    );
}

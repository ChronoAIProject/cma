use crate::store::MongoSandboxStore;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::AgentStore;
use layer2_core::sandbox::{Agent, AgentStatus};
use mongodb::{
    bson::{self, doc, Document},
    Collection,
};

pub(super) async fn assert_retained_child_settlement(
    peer: &MongoSandboxStore,
    rows: &Collection<Document>,
    published: &Agent,
    authority: &Document,
    original_lease: &Document,
) {
    assert_eq!(authority.get_document("op_lease").unwrap(), original_lease);
    let lease: ActiveOpLease = bson::deserialize_from_document(original_lease.clone()).unwrap();
    assert_eq!(published.operation_fence(), lease.op_fence);
    if published.status != AgentStatus::Ready {
        assert!(!authority.contains_key("agent_settled_operation"));
        assert_eq!(published.operation_lease(), Some(&lease));
        return;
    }
    let marker = doc! {
        "operation_id": &lease.op_id,
        "op_fence": i64::try_from(lease.op_fence).unwrap(),
        "observation_generation": i64::try_from(published.revision).unwrap(),
    };
    assert_eq!(
        authority.get_document("agent_settled_operation").unwrap(),
        &marker
    );
    assert!(published.operation_lease().is_none());
    assert!(published.work.is_settled());
    let selector = doc! {"_id": published.id.as_str()};
    let mut mismatched = marker.clone();
    mismatched.insert("op_fence", i64::try_from(lease.op_fence).unwrap() + 1);
    for update in [
        doc! {"$unset": {"agent_settled_operation": ""}},
        doc! {"$set": {"agent_settled_operation": mismatched}},
    ] {
        assert_eq!(
            rows.update_one(selector.clone(), update)
                .await
                .unwrap()
                .matched_count,
            1
        );
        let unsettled = peer.get_agent(&published.id).await.unwrap().unwrap();
        assert_eq!(unsettled.operation_lease(), Some(&lease));
        assert!(!unsettled.work.is_settled());
    }
    assert_eq!(
        rows.update_one(
            selector.clone(),
            doc! {"$set": {"agent_settled_operation": marker}}
        )
        .await
        .unwrap()
        .matched_count,
        1
    );
    assert_eq!(rows.find_one(selector).await.unwrap().unwrap(), *authority);
    assert_eq!(
        peer.get_agent(&published.id).await.unwrap().as_ref(),
        Some(published)
    );
}

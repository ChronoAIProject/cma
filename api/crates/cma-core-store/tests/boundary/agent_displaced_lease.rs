//! A member ends only the exact lease that it held, and only while the lease lives.
use super::mongo_peer::Peer;
use cma_core_store::agent_worker_store::displaced_lease::rules::*;
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::OpExecPhase;
use layer2_core::{sandbox::store::SandboxStoreError, AgentId};
use mongodb::bson::{doc, Document};

const MOST: u64 = i64::MAX as u64;

fn held(phase: OpExecPhase) -> ActiveOpLease {
    let (id, kind) = ("operation-a".into(), MajorOpKind::RestartAgent);
    let mut lease = ActiveOpLease::successor(None, id, kind, "member-a".into(), 1_000).unwrap();
    lease.op_fence = 7;
    lease.phase = phase;
    lease
}

/// Ask for the release while the peer matches this many rows.
async fn release(
    lease: &ActiveOpLease,
    matched: i32,
) -> (Result<bool, SandboxStoreError>, Vec<Document>) {
    let peer = Peer::start(move |_| Some(doc! {"ok": 1, "n": matched, "nModified": matched})).await;
    let agent = AgentId("agent-a".into());
    let store = peer.store();
    let released = store
        .release_displaced_agent_operation_lease(&agent, lease)
        .await;
    (released, peer.sent())
}

#[tokio::test]
async fn a_release_names_the_whole_lease() {
    for (phase, phases) in [
        (
            OpExecPhase::Executing,
            vec!["executing", "fencing_rollback"],
        ),
        (OpExecPhase::FencingRollback, vec!["fencing_rollback"]),
    ] {
        let lease = held(phase);
        let (released, sent) = release(&lease, 1).await;
        assert_eq!(released, Ok(true));
        let [command] = &sent[..] else {
            panic!("one write is sent: {sent:?}")
        };
        assert_eq!(command.get_str("update").ok(), Some("agents"));
        let concern = command.get_document("writeConcern").unwrap();
        assert_eq!(concern.get_str("w").ok(), Some("majority"));
        let [update] = &command.get_array("updates").unwrap()[..] else {
            panic!("one row is written")
        };
        let update = update.as_document().unwrap();
        assert!(!update.get_bool("multi").unwrap_or(false));
        assert!(!update.get_bool("upsert").unwrap_or(false));
        let filter = doc! {
            "_id": "agent-a",
            "op_lease.op_id": "operation-a",
            "op_lease.op_kind": "restart_agent",
            "op_lease.op_fence": 7_i64,
            "op_lease.owner_member": "member-a",
            "op_lease.deadline_at_ms": lease.deadline_at_ms,
            "op_lease.phase": {"$in": phases},
            "$expr": {"$and": [
                {"$in": [{"$type": "$op_lease.lease_until_ms"}, ["int", "long"]]},
                {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
            ]},
        };
        assert_eq!(update.get_document("q").unwrap(), &filter);
        let ends = doc! {"$set": {"op_lease.lease_until_ms": {"$max": [
            1_i64, {"$subtract": [{"$toLong": "$$NOW"}, 1_000_i64]},
        ]}}};
        assert_eq!(update.get_array("u").unwrap(), &vec![ends.into()]);
    }
    // The lease ended, moved to another member or changed its fence.
    let (released, sent) = release(&held(OpExecPhase::Executing), 0).await;
    assert_eq!((released, sent.len()), (Ok(false), 1));
}

#[tokio::test]
async fn only_an_owned_lease_with_a_stored_fence_is_released() {
    for (owner, fence, expected) in [
        ("", 7, LeaseRelease::Unowned),
        ("", MOST + 1, LeaseRelease::Unowned),
        ("member-a", MOST + 1, LeaseRelease::Unreadable),
        ("member-a", MOST, LeaseRelease::Held { fence: i64::MAX }),
        ("member-a", 0, LeaseRelease::Held { fence: 0 }),
    ] {
        assert_eq!(lease_release(owner, fence), expected);
    }
    let mut unnamed = held(OpExecPhase::Executing);
    unnamed.owner_member = String::new();
    assert_eq!(release(&unnamed, 1).await, (Ok(false), Vec::new()));
    let mut unreadable = held(OpExecPhase::Executing);
    unreadable.op_fence = MOST + 1;
    let refusal = SandboxStoreError::Corrupt("Agent op_fence exceeds i64".into());
    assert_eq!(release(&unreadable, 1).await, (Err(refusal), Vec::new()));
}

#[test]
fn a_released_lease_has_already_ended() {
    let ended = ended_lease();
    assert_eq!((ended.first_ms, ended.before_now_ms), (1, 1_000));
}

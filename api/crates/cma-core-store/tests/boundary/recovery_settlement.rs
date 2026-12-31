//! What a worker may do with the accepted work of a capacity recovery.
use super::adoption_store::PeerLog;
use super::agent_log_legacy_proof::agent_at;
use super::mongo_peer::{found, Peer};
use super::pending_adoption::sandbox;
use super::recovery_authority::{granted, rows, Collections, Row, ORDER};
use super::recovery_carrier_fixture::work;
use cma_core_store::{
    agent_capacity_recovery::{
        authority::{capture, RecoveryAuthority, RecoveryStore},
        settlement::{rules::*, *},
        COLLECTION,
    },
    agent_log_segments::{
        log_store::SegmentLogStore, transaction_scope::TransactionScope, TransactionLogError,
    },
};
use futures_util::future::BoxFuture;
use layer2_core::{
    resource_access::ResourceAccessSnapshot,
    sandbox::{
        agent_capacity_recovery::{
            state::{
                ConfirmedNativeState, RecoveryClaim, RecoveryConfirmation, RecoveryRequest,
                RecoveryWork,
            },
            CapacityRecoveryDisposition,
        },
        store::SandboxStoreError,
        AgentStatus,
    },
    SandboxId, WorkspaceId,
};
use mongodb::bson::{doc, Document};

const NOW: &str = "2026-11-11T00:00:00Z";
const LATER: &str = "2026-11-11T00:01:00Z";
const LIVE: &str = "live_agent_count";

#[test]
fn only_an_ended_agent_supersedes_its_work() {
    use CapacityRecoveryDisposition as D;
    let every = [
        (D::EvidenceRequired, false),
        (D::ContinueOriginalWork, false),
        (D::ParentRecoveryRequired, false),
        (D::ParentNotReady, false),
        (D::CleanupOnly, true),
        (D::TerminalPreserved, true),
        (D::LeaseActive, false),
        (D::NotCapacityFailure, false),
        (D::LineageMismatch, false),
        (D::InvalidState, false),
        (D::NativeIdentityRequired, false),
        (D::HomeIdentityRequired, false),
        (D::OpenReceiptRequired, false),
        (D::EffectReconciliationRequired, false),
        (D::FailureEvidenceMismatch, false),
        (D::SourceChanged, false),
    ];
    for (disposition, superseded) in every {
        assert_eq!(
            claim_is_superseded(disposition.into()),
            superseded,
            "{disposition:?}"
        );
    }
}

#[test]
fn a_worker_holds_only_the_granted_lease() {
    assert_eq!(granted_lease(Some(7)), Lease::Granted(7));
    assert_eq!(granted_lease(None::<u8>), Lease::Waiting);
}

#[test]
fn the_next_agent_has_exactly_the_next_revision() {
    let mut current = agent_at(1);
    current.revision = 8;
    let next = advance(&current, LATER).unwrap();
    assert_eq!((next.revision, next.updated_at.as_str()), (9, LATER));
    let mut expected = current.clone();
    expected.revision = 9;
    expected.updated_at = LATER.into();
    assert_eq!(next, expected);
    current.revision = u64::MAX;
    let refused = advance(&current, LATER);
    assert!(matches!(refused, Err(SandboxStoreError::Conflict)));
}

/// The peer answers the count, so its place among the commands is visible.
pub(super) fn live_agents<'a>(
    log: &'a PeerLog,
    sandbox: &'a SandboxId,
    workspace: &'a WorkspaceId,
    scope: &'a mut TransactionScope<'_>,
) -> BoxFuture<'a, Result<u64, TransactionLogError>> {
    Box::pin(async move {
        let counts = log.client().database("peer_fixture").collection(LIVE);
        let filter = doc! {"sandbox": sandbox.as_str(), "workspace": workspace.as_str()};
        let row: Document = scope.find_one(&counts, filter).await.unwrap().unwrap();
        Ok(row.get_i64("live").unwrap() as u64)
    })
}

/// A decision for one accepted request.
struct Accepted {
    snapshot: ResourceAccessSnapshot,
    request: RecoveryRequest,
}

impl RecoveryAuthority for Accepted {
    fn snapshot(&self) -> &ResourceAccessSnapshot {
        &self.snapshot
    }
    fn require(&self) -> Result<(), TransactionLogError> {
        Ok(())
    }
    fn require_request(&self, request: &RecoveryRequest) -> Result<(), TransactionLogError> {
        if &self.request == request {
            return Ok(());
        }
        Err(SandboxStoreError::AuthorityEnded.into())
    }
}

fn request() -> RecoveryRequest {
    let agent = agent_at(1);
    RecoveryRequest {
        agent_id: agent.id,
        creation_key: agent.creation_key,
        creation_fingerprint: agent.creation_fingerprint,
        failure_seq: 7,
        requested_at: NOW.into(),
    }
}

/// A peer with the ancestry of the Agent and one count of its live siblings.
async fn peer(rows: Vec<Row>, live: i64) -> Peer {
    Peer::start(move |command| {
        let collection = command.get_str("find").ok()?;
        if collection == LIVE {
            return found(command, vec![doc! {"live": live}]);
        }
        let id = command.get_document("filter").unwrap().get_str("_id").ok();
        let matching = rows
            .iter()
            .filter(|(name, key, _)| *name == collection && Some(key.as_str()) == id);
        found(command, matching.map(|(_, _, row)| row.clone()).collect())
    })
    .await
}

/// The collections of all commands in their order.
fn touched(peer: &Peer) -> Vec<String> {
    let sent = peer.sent().into_iter().map(|command| {
        let (_, collection) = command.iter().next().unwrap();
        collection.as_str().unwrap().to_owned()
    });
    sent.collect()
}

#[derive(Clone, Copy, Debug)]
enum Call {
    Claim,
    Complete,
    Retry,
}

/// The refusal of one call and the collections it reached.
async fn refused(call: Call, accepted: RecoveryRequest) -> (TransactionLogError, Vec<String>) {
    let peer = peer(rows(), 0).await;
    let (log, core, collections) = (PeerLog::new(&peer), peer.store(), Collections::new(&peer));
    let store = RecoveryStore {
        log: &log,
        core: &core,
        lineage: collections.records(),
    };
    let authorized = &Accepted {
        snapshot: granted(),
        request: accepted,
    };
    let mut session = peer.client.start_session().await.unwrap();
    let scope = &mut TransactionScope::start(&mut session).await.unwrap();
    peer.sent();
    let held = RecoveryClaim {
        work: RecoveryWork {
            request: request(),
            ..work()
        },
        agent: agent_at(1),
    };
    let refusal = match call {
        Call::Claim => {
            let input = ClaimRequest {
                authorized,
                request: &request(),
                holder: "worker",
                now: NOW,
                expires_at: LATER,
            };
            claim(&store, live_agents, input, scope).await.err()
        }
        Call::Complete => {
            let confirmation = RecoveryConfirmation {
                operation_key: request().key().unwrap(),
                target: held.work.target.clone(),
                authority_fence: 8,
                native_state: ConfirmedNativeState::Idle,
            };
            let done = complete(
                &store,
                live_agents,
                authorized,
                &held,
                &confirmation,
                NOW,
                scope,
            )
            .await;
            done.err()
        }
        Call::Retry => {
            let again = retry(&store, live_agents, authorized, &held, NOW, LATER, scope).await;
            again.err()
        }
    };
    (refusal.expect("nothing was recorded"), touched(&peer))
}

#[tokio::test]
async fn accepted_work_needs_its_recorded_result() {
    for call in [Call::Claim, Call::Complete, Call::Retry] {
        let mut other = request();
        other.failure_seq += 1;
        let (refusal, reached) = refused(call, other).await;
        assert!(
            matches!(
                refusal,
                TransactionLogError::Domain(SandboxStoreError::AuthorityEnded)
            ),
            "{call:?}"
        );
        assert!(reached.is_empty(), "{call:?}: {reached:?}");

        let (refusal, reached) = refused(call, request()).await;
        assert!(
            matches!(
                refusal,
                TransactionLogError::Domain(SandboxStoreError::Conflict)
            ),
            "{call:?}"
        );
        assert_eq!(reached[..7], ORDER, "{call:?}");
        assert_eq!(reached[7..], [COLLECTION], "{call:?}");
    }
}

/// Write one step from a failed Agent to the given status. Gives the answer and what it reached.
async fn step(next: AgentStatus, live: i64) -> (Result<(), TransactionLogError>, Vec<String>) {
    let (mut snapshot, mut rows) = (granted(), rows());
    let stopped = snapshot.lineage.agent.as_mut().unwrap();
    stopped.status = AgentStatus::Failed;
    rows[0].2.insert("status", "failed");
    let mut following = stopped.clone();
    following.status = next;
    let peer = peer(rows, live).await;
    let (log, core, collections) = (PeerLog::new(&peer), peer.store(), Collections::new(&peer));
    let store = RecoveryStore {
        log: &log,
        core: &core,
        lineage: collections.records(),
    };
    let authorized = &Accepted {
        snapshot,
        request: request(),
    };
    let mut session = peer.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    let id = agent_at(1).id;
    let current = capture(&store.lineage, authorized, &id, &mut scope).await;
    peer.sent();
    let written = work();
    let step = Step {
        authorized,
        current: &current.unwrap_or_else(|_| panic!("the unchanged access holds")),
        work: &written,
        next_work: &written,
        next: &following,
        logs: &[],
        now: NOW,
    };
    let answer = persist(&store, live_agents, &mut scope, step).await;
    (answer, touched(&peer))
}

#[tokio::test]
async fn a_step_fences_its_parents_and_then_needs_a_free_slot() {
    let parents = ["sandboxes", "workspaces", "worktrees"];
    let limit = sandbox().limits.max_agents_per_workspace;

    let (full, reached) = step(AgentStatus::Ready, limit.into()).await;
    assert!(matches!(
        full,
        Err(TransactionLogError::Domain(SandboxStoreError::AgentLimitReached { limit: most, live }))
            if (most, live) == (limit, limit)
    ));
    assert_eq!(reached[..3], parents);
    assert_eq!(reached[3..], [LIVE], "refused before the log is read");

    let (free, reached) = step(AgentStatus::Ready, i64::from(limit) - 1).await;
    assert!(free.is_err(), "the fixture has no segmented log");
    assert_eq!(reached[..4], ["sandboxes", "workspaces", "worktrees", LIVE]);
    assert_eq!(reached[4], "agents", "the log is captured next");

    let (stopped, reached) = step(AgentStatus::Failed, limit.into()).await;
    assert!(stopped.is_err(), "the fixture has no segmented log");
    assert_eq!(reached[..3], parents);
    assert_eq!(reached[3], "agents", "a stopped Agent needs no slot");
}

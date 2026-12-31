use super::agent_log_legacy_proof::{agent_at, UnansweredStore};
use cma_core_store::{
    agent_log_codec::log_document,
    agent_log_segments::{
        active_proof::prepare_command::{rules::CommitDisposition, PrepareTransaction},
        log_store::SegmentLogStore,
        TransactionLogError,
    },
    agent_log_storage::{
        inactivity::{
            audit::{rules::*, *},
            encode_progress, invalid, Preparation, PROGRESS_FIELD,
        },
        metadata::hash_raw,
        INTEGRITY_FIELD,
    },
};
use futures_util::future::BoxFuture;
use layer2_core::{
    ids::{AgentId, WorkspaceId},
    sandbox::{
        store::SandboxStoreError, Agent, AgentLogEntry, AgentLogKind, SandboxAgentLogActivity,
    },
};
use mongodb::{
    bson::{doc, Document, RawDocumentBuf},
    ClientSession,
};

impl PrepareTransaction for UnansweredStore {
    fn start<'a>(&'a self, _: &'a mut ClientSession) -> BoxFuture<'a, mongodb::error::Result<()>> {
        Box::pin(async {
            self.effect("start");
            Ok(())
        })
    }
    fn abort<'a>(&'a self, _: &'a mut ClientSession) -> BoxFuture<'a, ()> {
        Box::pin(async { self.effect("abort") })
    }
    fn commit<'a>(&'a self, _: &'a mut ClientSession) -> BoxFuture<'a, CommitDisposition> {
        Box::pin(async { unreachable!("an unanswered Agent read comes first") })
    }
}

impl DormantLogStore for UnansweredStore {
    fn transaction(&self) -> &dyn PrepareTransaction {
        self
    }
    fn envelope_filter(_: &Agent, _: &Document) -> Result<Document, SandboxStoreError> {
        unreachable!("an unanswered Agent read comes first")
    }
    fn activity(_: &Document, _: &Agent, _: &AgentLogEntry) -> SandboxAgentLogActivity {
        unreachable!("an unanswered Agent read comes first")
    }
}

#[tokio::test]
async fn a_refused_page_aborts_its_transaction() {
    let store = UnansweredStore::new(true).await;
    let agent = agent_at(4);
    let advanced = advance(&store, &agent).await;
    assert!(matches!(advanced, Err(TransactionLogError::Driver(_))));
    assert_eq!(store.effects(), ["start", "abort"]);

    let mut session = store.client().start_session().await.unwrap();
    let mut left = 100;
    let proof = current(&store, &agent, &mut left, &mut session).await;
    assert!(matches!(proof, Err(TransactionLogError::Driver(_))));
    let size = point_size(&store, &agent, 1, &mut session).await;
    assert!(matches!(size, Err(TransactionLogError::Driver(_))));
    let sizes = page_sizes(&store, &agent, Some(u64::MAX), &mut session).await;
    assert!(matches!(
        sizes,
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_)))
    ));
    assert_eq!(left, 100);
    assert!(store.effects().is_empty());
}

#[test]
fn progress_follows_the_exact_stored_proof() {
    let row = doc! { INTEGRITY_FIELD: 7_i64 };
    let mut encoded = vec![24, 0, 0, 0, 0x12];
    encoded.extend(b"integrity\0");
    encoded.extend([7, 0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(integrity_tag(&row), Ok(Some(hash_raw(&encoded))));
    assert_eq!(integrity_tag(&doc! {}), Ok(None));

    let agent = agent_at(4);
    let mut revised = agent.clone();
    revised.revision += 1;
    let progress = start_progress(&agent, integrity_tag(&row).unwrap());
    let resumed = |agent: &Agent, proof: i64| {
        let row = doc! {
            INTEGRITY_FIELD: proof,
            PROGRESS_FIELD: encode_progress(&progress).unwrap(),
        };
        read_progress(agent, &row).map(|progress| progress.is_some())
    };
    assert_eq!(resumed(&agent, 7), Ok(true));
    assert_eq!(resumed(&agent, 8), Ok(false), "another stored proof");
    assert_eq!(resumed(&revised, 7), Ok(false), "a later revision");
    assert_eq!(resumed(&agent_at(3), 7), Err(invalid()), "a shorter log");
    assert!(read_progress(&agent, &row).unwrap().is_none());
    assert!(progress.state == Preparation::Pending && progress.through == 0);

    let entry = |seq, workspace: WorkspaceId| AgentLogEntry {
        agent_id: agent.id.clone(),
        seq,
        appended_at: "2026-12-31T00:00:00Z".into(),
        kind: AgentLogKind::Created {
            workspace_id: workspace,
            worktree_id: agent.creation_worktree_id().clone(),
        },
    };
    let raw = |entry| RawDocumentBuf::try_from(&log_document(&entry).unwrap()).unwrap();
    let own = raw(entry(1, agent.workspace_id.clone()));
    assert_eq!(decode(&own, &agent, 1).unwrap().seq, 1);
    assert_eq!(decode(&own, &agent, 2), Err(invalid()));
    let mut foreign = agent.clone();
    foreign.id = AgentId("another-agent".into());
    assert_eq!(decode(&own, &foreign, 1), Err(invalid()));
    let moved = raw(entry(1, WorkspaceId("another-workspace".into())));
    assert_eq!(decode(&moved, &agent, 1), Err(invalid()));
}

#[test]
fn an_audit_reads_one_bounded_page_at_a_time() {
    let resumed = |stored, tag: Option<[u8; 2]>, digest: Result<Option<[u8; 2]>, u8>| {
        resumes_audit(stored, (2, 4), tag.as_ref(), || digest)
    };
    assert_eq!(resumed((2, 4), Some([7, 1]), Ok(Some([7, 1]))), Ok(true));
    assert_eq!(resumed((2, 4), None, Ok(None)), Ok(true));
    for (tag, digest) in [
        (Some([7, 1]), Some([7, 2])),
        (Some([7, 1]), None),
        (None, Some([7, 1])),
    ] {
        assert_eq!(resumed((2, 4), tag, Ok(digest)), Ok(false), "a stale tag");
    }
    assert_eq!(resumed((2, 4), Some([7, 1]), Err(3)), Err(3));
    assert_eq!(resumed((1, 4), Some([7, 1]), Err(3)), Ok(false));

    let valid = |through, bytes, lineage, tail, state| {
        let stored = StoredAudit {
            revision: 2,
            head: 9,
            through,
            bytes,
            lineage,
            tail,
            state,
        };
        stored_audit_valid(&stored, &[5, 6], (2, 9), (15, 90))
    };
    assert!(valid(4, 30, &[5, 6], &[7, 1], AuditState::Pending));
    assert!(!valid(4, 30, &[5, 7], &[7, 1], AuditState::Pending));
    assert!(valid(0, 0, &[5, 6], &[0, 0], AuditState::Pending));
    assert!(!valid(0, 0, &[5, 6], &[0, 1], AuditState::Pending));
    assert!(!valid(4, 30, &[5, 6], &[7, 1], AuditState::Certified));

    use AuditState::{ByteLimit, Certified, Pending};
    assert_eq!(activity_proof(None::<(u8, _)>), ActivityProof::Missing);
    assert_eq!(activity_proof(Some((7, Pending))), ActivityProof::Preparing);
    assert_eq!(
        activity_proof(Some((7, ByteLimit))),
        ActivityProof::ByteLimit
    );
    assert_eq!(activity_proof(Some((7, Certified))), ActivityProof::Read(7));
    assert_eq!(audit_step(None::<(u8, _)>), AuditStep::Start);
    assert_eq!(audit_step(Some((7, Pending))), AuditStep::Resume(7));
    assert_eq!(audit_step(Some((7, Certified))), AuditStep::Finished(7));
    assert_eq!(audit_step(Some((7, ByteLimit))), AuditStep::Finished(7));
    assert!(permits_audit(9, 9) && !permits_audit(0, 9) && !permits_audit(10, 9));
    assert!(reads_stored_proof(Some(40), 40) && reads_stored_proof(None, 40));
    assert!(!reads_stored_proof(Some(41), 40));
    assert_eq!([0, 1].map(audited_position), [None, Some(1)]);
    assert_eq!(next_size_row(4, Some(5)), Some(5));
    assert_eq!(
        [Some(6), None].map(|row| next_size_row(4, row)),
        [None, None]
    );

    let sizes = [30, 50, 21];
    assert_eq!(audit_page(&sizes, 100), AuditPage::Rows(2));
    assert_eq!(audit_page(&sizes, 101), AuditPage::Rows(3));
    assert_eq!(audit_page(&sizes, 29), AuditPage::TooLarge);
    assert_eq!(audit_page(&[], 29), AuditPage::Rows(0));
    assert_eq!(page_interval(4, 3), Some((5, 7)));
    assert_eq!(
        [(4, 0), (u64::MAX, 1)].map(|(at, rows)| page_interval(at, rows)),
        [None, None]
    );
    assert!(finishes_audit(9, 9) && !finishes_audit(8, 9));
    assert!(progress_saved(1) && !progress_saved(0) && !progress_saved(2));
    assert_eq!(
        [40, 41].map(|size| anchor_allowance(40, size)),
        [Some(0), None]
    );
    let row =
        |size, digests| measured_row(size, 40, digests, |left: &u8, right: &u8| left == right);
    assert!(row(40, None) && row(40, Some((&7, &7))));
    assert!(!row(41, None) && !row(40, Some((&7, &8))) && !row(41, Some((&7, &7))));
    assert!(audited_row("agent", "agent", 5, 5));
    assert!(!audited_row("other", "agent", 5, 5) && !audited_row("agent", "agent", 6, 5));
}

use super::agent_log_legacy_proof::{agent_at, LentStore};
use cma_core_store::agent_log_segments::{
    capture_point_context::PointFormat,
    current_publication::{self, rules::*},
    digest,
    publication::{agent_digest, identity, Publication, PublicationIdentity},
    writer_readback::{self, rules::*},
    writer_reconcile::Outcome,
    Head, TransactionLogError, MIGRATION, READER,
};
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogEntry, AgentLogKind};
use mongodb::bson::doc;

const TIME: &str = "2026-12-31T00:00:00Z";

fn operation() -> PublicationIdentity {
    PublicationIdentity {
        key: "fixture-readback".into(),
        fingerprint: digest::binary(vec![3; 32]),
        appended_at: TIME.into(),
    }
}

fn entry(agent: &Agent, seq: u64) -> AgentLogEntry {
    AgentLogEntry {
        agent_id: agent.id.clone(),
        seq,
        appended_at: TIME.into(),
        kind: AgentLogKind::AgentMessage {
            content: format!("row {seq}"),
        },
    }
}

/// The receipt that produced this Agent, and the head it certified.
pub(super) fn published(agent: &Agent) -> (Head, Publication) {
    let incarnation = digest::incarnation(agent);
    let last = agent.conversation.last_seq as i64;
    let head = Head {
        agent_id: agent.id.to_string(),
        format_version: 1,
        incarnation: incarnation.clone(),
        revision: 8,
        active_ordinal: 0,
        active_start_seq: 1,
        last_seq: last,
        active_count: last,
        active_bytes: 100,
        previous_seal: None,
        lifetime_count: last,
        lifetime_bytes: 100,
        projection_format: 1,
        evidence_generation: "initial".into(),
        projection_through: last,
        migration_id: MIGRATION.into(),
        required_reader: READER.into(),
    };
    let request = operation();
    let receipt = Publication {
        id: identity(agent.id.as_str(), &incarnation, &request.key),
        format_version: 2,
        agent_id: agent.id.to_string(),
        incarnation,
        publication_key: request.key,
        fingerprint: request.fingerprint,
        appended_at: request.appended_at,
        expected_revision: agent.revision as i64 - 1,
        expected_seq: last - 2,
        first_seq: last - 1,
        last_seq: last,
        result_revision: agent.revision as i64,
        head_revision: 8,
        active_ordinal: 0,
        previous_seal: None,
        result_digest: digest::binary([5; 32]),
        agent_digest: Some(agent_digest(agent).unwrap()),
    };
    (head, receipt)
}

#[tokio::test]
async fn an_unanswered_read_never_settles_a_publication() {
    let store = LentStore::new(true).await;
    let agent = agent_at(4);
    let logs = [entry(&agent, 3), entry(&agent, 4)];
    let mut session = store.session().await;
    let unavailable = |error| matches!(error, SandboxStoreError::Unavailable(_));

    let result = digest::binary([5; 32]);
    let read = writer_readback::reconcile_transaction(
        store.logs(),
        &operation(),
        &agent,
        &logs,
        &result,
        &mut session,
    )
    .await;
    assert!(unavailable(read.err().unwrap()));
    let mut invalid = operation();
    invalid.key.clear();
    let read =
        writer_readback::reconcile(store.logs(), &invalid, &agent, &logs, &result, &mut session)
            .await;
    assert!(!matches!(
        read,
        Ok(Outcome::Unknown | Outcome::Recorded(_)) | Err(SandboxStoreError::Unavailable(_))
    ));
    let kind = &logs[0].kind;
    let read = writer_readback::replay(store.logs(), &agent.id, &operation(), kind).await;
    assert!(unavailable(read.unwrap_err()));

    // A row without the segmented format, and a row of another Agent state, are refused unread.
    let (_, receipt) = published(&agent);
    let format = |last: i64| {
        doc! {
            "last": last, "document_schema_version": 2_i64, "agent_log_format": "segmented_v1",
            "agent_log_incarnation": digest::incarnation(&agent), "agent_log_head_revision": 8_i64,
        }
    };
    let legacy = doc! { "last": 4_i64, "document_schema_version": 1_i64 };
    for (row, driver) in [(legacy, false), (format(3), false), (format(4), true)] {
        let read =
            writer_readback::retained(store.logs(), &receipt, &agent, &row, &mut session, false)
                .await;
        match read.unwrap_err() {
            TransactionLogError::Driver(_) => assert!(driver),
            TransactionLogError::Domain(error) => {
                assert!(!driver && matches!(error, SandboxStoreError::Corrupt(_)));
            }
        }
    }
}

#[test]
fn an_attempt_is_settled_only_by_its_own_rows() {
    let agent = agent_at(4);
    let logs = [entry(&agent, 3), entry(&agent, 4)];
    let same = <AgentLogEntry as PartialEq>::eq;
    assert_eq!(attempted_row(&logs, 0, &logs[0], same), Some(1));
    assert_eq!(attempted_row(&logs, 1, &logs[1], same), Some(2));
    assert_eq!(attempted_row(&logs, 0, &logs[1], same), None);
    assert_eq!(attempted_row(&logs, 2, &logs[1], same), None);
    let mut later = logs[0].clone();
    later.appended_at = "2026-12-31T00:00:01Z".into();
    assert_eq!(attempted_row(&logs, 0, &later, same), None);
    assert!(rows_settled(2, logs.len()) && !rows_settled(1, logs.len()));
}

#[test]
fn a_retained_receipt_reads_its_exact_range() {
    let agent = agent_at(4);
    let (own, other) = (digest::incarnation(&agent), "b".repeat(64));
    let same = <Agent as PartialEq>::eq;
    let id = agent.id.as_str();
    let owned = |stored: &Agent, owner, incarnation: &str| {
        retained_source(stored, &agent, same, (owner, id), (incarnation, &own))
    };
    assert!(owned(&agent, id, &own));
    assert!(!owned(&agent_at(5), id, &own));
    assert!(!owned(&agent, "agt_other", &own));
    assert!(!owned(&agent, id, &other));

    let rows = |count, limit| Some(RetainedRows { count, limit });
    assert_eq!(retained_rows(4, 6), rows(2, 2));
    assert_eq!(retained_rows(4, 4), rows(0, 1));
    assert_eq!(retained_rows(0, 65_535), rows(65_535, 65_535));
    assert_eq!(retained_rows(0, 65_536), None);
    assert_eq!(retained_rows(5, 4), None);
    assert!(recorded_time(TIME, TIME) && !recorded_time("2026-12-31T00:00:01Z", TIME));
}

#[test]
fn a_current_proof_has_one_newest_receipt() {
    assert!(witness_source(PointFormat::Segmented) && !witness_source(PointFormat::Legacy));
    assert_eq!(witness_step(None, 8), WitnessStep::Newest);
    assert_eq!(witness_step(Some(8), 7), WitnessStep::Older);
    assert_eq!(witness_step(Some(8), 8), WitnessStep::Refuse);
    assert_eq!(witness_step(Some(8), 9), WitnessStep::Refuse);
    assert!(witness_row_admitted(1, 16, 16) && witness_row_admitted(2, 16, 16));
    assert!(!witness_row_admitted(3, 16, 16) && !witness_row_admitted(1, 17, 16));

    let agent = agent_at(4);
    let same = <Agent as PartialEq>::eq;
    let changed = agent_at(5);
    assert!(proof_current(("cma", "cma"), (&agent, &agent), same));
    assert!(!proof_current(("cma", "other"), (&agent, &agent), same));
    assert!(!proof_current(("cma", "cma"), (&agent, &changed), same));

    let (head, receipt) = published(&agent);
    current_publication::require_binding(&agent, &head, &receipt).unwrap();
    let mut audited = head.clone();
    audited.revision += 1;
    current_publication::require_binding(&agent, &audited, &receipt).unwrap();
    let refused = |head: &Head, receipt: &Publication| {
        current_publication::require_binding(&agent, head, receipt)
            == Err(SandboxStoreError::Conflict)
    };
    let mut other = receipt.clone();
    other.agent_digest = Some(agent_digest(&changed).unwrap());
    assert!(refused(&head, &other));
    let mut later = receipt.clone();
    later.head_revision += 1;
    assert!(refused(&head, &later));
    let mut sealed = head;
    sealed.active_ordinal = 1;
    sealed.active_start_seq = 3;
    sealed.active_count = 2;
    sealed.previous_seal = Some(digest::binary([7; 32]));
    assert!(refused(&sealed, &receipt));
}

#[test]
fn a_transaction_error_keeps_its_domain_refusal() {
    use cma_core_store::agent_log_reads::transaction_error;
    for (kind, refusal) in super::agent_log_refusals::every_refusal() {
        let error = || TransactionLogError::Domain(refusal.clone());
        assert_eq!(transaction_error(error()), refusal, "{kind}");
        assert_eq!(
            writer_readback::publication_error(error()),
            refusal,
            "{kind}"
        );
    }
    let driver = || mongodb::error::Error::custom("driver detail");
    assert_eq!(
        transaction_error(TransactionLogError::Driver(driver())),
        SandboxStoreError::Unavailable(driver().to_string())
    );
    assert_eq!(
        writer_readback::publication_error(TransactionLogError::Driver(driver())),
        SandboxStoreError::Unavailable("Agent log publication outcome remains unresolved".into())
    );
}

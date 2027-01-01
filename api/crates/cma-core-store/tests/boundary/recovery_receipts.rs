use super::adoption_store::PeerLog;
use super::mongo_peer::{found, Peer};
use super::recovery_carrier_fixture::{agent, stored, NOW};
use cma_core_store::{
    agent_capacity_recovery::{
        receipts::{
            read, require_current_result, require_source, same_result_position, step_key,
            verify_binding,
        },
        records::{encode, StoredRecovery},
        COLLECTION,
    },
    agent_log_segments::{
        digest, incarnation,
        publication::{self, Publication},
        transaction_scope::TransactionScope,
        Head, Seal, TransactionLogError, MIGRATION, PUBLICATIONS, READER, SEGMENTS,
    },
};
use layer2_core::sandbox::{
    agent_capacity_recovery::state::RecoveryPhase, store::SandboxStoreError, Agent, AgentLogEntry,
    AgentLogKind, AgentStatus,
};
use mongodb::bson::{doc, serialize_to_document, spec::BinarySubtype, Binary, Document};

fn receipt(agent: &Agent, stored: &StoredRecovery) -> Publication {
    let identity = stored.work.admission_identity().unwrap();
    let key = if stored.work.revision == 1 {
        identity.key
    } else {
        format!("{}:step:{}", identity.key, stored.work.revision)
    };
    let receipt = Publication {
        id: publication::identity(agent.id.as_str(), &incarnation(agent), &key),
        format_version: 1,
        agent_digest: None,
        agent_id: agent.id.0.clone(),
        incarnation: incarnation(agent),
        publication_key: key,
        fingerprint: Binary {
            subtype: BinarySubtype::Generic,
            bytes: identity.fingerprint.to_vec(),
        },
        appended_at: stored.result.published_at.clone(),
        expected_revision: stored.result.agent_revision as i64 - 1,
        expected_seq: stored.result.through_seq as i64
            - i64::from(stored.work.phase == RecoveryPhase::Completed),
        first_seq: stored.result.through_seq as i64
            + i64::from(stored.work.phase != RecoveryPhase::Completed),
        last_seq: stored.result.through_seq as i64,
        result_revision: stored.result.agent_revision as i64,
        head_revision: 1,
        active_ordinal: 0,
        previous_seal: None,
        result_digest: stored.result.digest(&stored.work).unwrap(),
    };
    receipt.validate().unwrap();
    receipt
}

fn completed() -> (
    Agent,
    StoredRecovery,
    Publication,
    Publication,
    AgentLogEntry,
) {
    let admitted = stored();
    let original = agent();
    let admission = receipt(&original, &admitted);
    let mut agent = original;
    agent.revision += 2;
    agent.conversation.last_seq += 1;
    agent.status = AgentStatus::Ready;
    let mut work = admitted.work;
    work.revision = 3;
    work.attempts = 1;
    work.next_fence += 1;
    work.phase = RecoveryPhase::Completed;
    work.completed_at = Some(NOW.into());
    let log = AgentLogEntry {
        agent_id: agent.id.clone(),
        seq: agent.conversation.last_seq,
        appended_at: NOW.into(),
        kind: AgentLogKind::StatusChanged {
            from: AgentStatus::Failed,
            to: AgentStatus::Ready,
        },
    };
    let stored = StoredRecovery::new(&agent, work, std::slice::from_ref(&log), NOW).unwrap();
    let latest = receipt(&agent, &stored);
    (agent, stored, admission, latest, log)
}

#[test]
fn capacity_recovery_receipt_survives_later_head_and_stop_without_replacing_result() {
    let (mut current, stored, admitted, latest, log) = completed();
    verify_binding(&current, &stored, &admitted, &latest).unwrap();
    let original = stored.clone();
    current.revision += 2;
    current.conversation.last_seq += 2;
    current.status = AgentStatus::Stopped;
    current.stopped_at = Some(NOW.into());
    verify_binding(&current, &stored, &admitted, &latest).unwrap();
    stored.result.require_logs(&stored.work, &[log]).unwrap();
    assert_eq!(stored, original);
    // A later head is not the original result; the witness retains the original hash.
    assert_ne!(
        stored.result.agent_digest,
        publication::result_digest(&current).unwrap()
    );
}

#[test]
fn capacity_recovery_original_receipt_survives_output_at_the_same_agent_revision() {
    let (mut current, stored, admitted, latest, _) = completed();
    let original = stored.clone();
    assert!(same_result_position(&current, &stored));
    current.conversation.last_seq += 1;
    assert_eq!(current.revision, stored.result.agent_revision);
    assert!(!same_result_position(&current, &stored));
    verify_binding(&current, &stored, &admitted, &latest).unwrap();
    assert_eq!(stored, original);
    // This only preserves the original receipt. Activation still requires the
    // separate scoped current-publication proof and fresh authority.
    assert_ne!(
        stored.result.agent_digest,
        publication::result_digest(&current).unwrap()
    );
}

#[test]
fn capacity_recovery_receipt_rejects_foreign_incarnation_and_changed_current_result() {
    let (current, stored, admitted, latest, _) = completed();
    for variant in 0..5 {
        let mut changed = current.clone();
        match variant {
            0 => changed.creation_fingerprint = "e".repeat(64),
            1 => changed.id = layer2_core::AgentId("another".into()),
            2 => changed.revision -= 1,
            3 => changed.conversation.last_seq -= 1,
            _ => changed.status = AgentStatus::Stopped,
        }
        assert!(verify_binding(&changed, &stored, &admitted, &latest).is_err());
    }
}

#[test]
fn capacity_recovery_receipt_rejects_carrier_and_publication_tampering() {
    let (current, stored, admitted, latest, _) = completed();
    for variant in 0..7 {
        let mut changed = stored.clone();
        match variant {
            0 => changed.work.attempts += 1,
            1 => changed.work.next_fence += 1,
            2 => changed.work.target.input_sha256 = "e".repeat(64),
            3 => changed.result.agent_digest.bytes[0] ^= 1,
            4 => changed.result.logs_digest.bytes[0] ^= 1,
            5 => changed.result.agent_revision += 1,
            _ => changed.work.request.requested_at = "2026-11-11T00:01:00Z".into(),
        }
        assert!(verify_binding(&current, &changed, &admitted, &latest).is_err());
    }
    for variant in 0..5 {
        let mut changed = latest.clone();
        match variant {
            0 => changed.result_digest.bytes[0] ^= 1,
            1 => changed.publication_key.push_str(":other-attempt"),
            2 => changed.expected_seq -= 1,
            3 => changed.expected_revision -= 1,
            _ => changed.appended_at = "2026-11-11T00:01:00Z".into(),
        }
        assert!(verify_binding(&current, &stored, &admitted, &changed).is_err());
    }
}

#[test]
fn capacity_recovery_compares_the_subtype_and_every_byte_of_a_retained_digest() {
    let (current, stored, admitted, latest, log) = completed();
    verify_binding(&current, &stored, &admitted, &latest).unwrap();
    stored
        .result
        .require_logs(&stored.work, std::slice::from_ref(&log))
        .unwrap();
    let changed_byte: [fn(&mut Binary); 2] = [
        |digest| digest.bytes[0] ^= 1,
        |digest| digest.bytes[31] ^= 1,
    ];
    let changed_subtype: fn(&mut Binary) =
        |digest| digest.subtype = BinarySubtype::UserDefined(0x80);
    for change in changed_byte.into_iter().chain([changed_subtype]) {
        let mut changed = stored.clone();
        change(&mut changed.result.logs_digest);
        assert!(changed
            .result
            .require_logs(&changed.work, std::slice::from_ref(&log))
            .is_err());
    }
    for change in changed_byte {
        let mut changed = stored.clone();
        change(&mut changed.result.agent_digest);
        // The publication names the changed result, so only the retained Agent digest can refuse it.
        let published = receipt(&current, &changed);
        assert!(matches!(
            verify_binding(&current, &changed, &admitted, &published),
            Err(SandboxStoreError::Conflict)
        ));
    }
    let mut changed = stored;
    changed_subtype(&mut changed.result.agent_digest);
    assert!(verify_binding(&current, &changed, &admitted, &latest).is_err());
}

#[tokio::test]
async fn capacity_recovery_retained_agent_digest_is_checked_before_activation() {
    let (current, stored, ..) = completed();
    assert!(same_result_position(&current, &stored));
    let changes: [fn(&mut Binary); 4] = [
        |_| {},
        |digest| digest.bytes[0] ^= 1,
        |digest| digest.bytes[31] ^= 1,
        |digest| digest.subtype = BinarySubtype::UserDefined(0x80),
    ];
    let peer = Peer::start(|command| found(command, vec![])).await;
    let mut session = peer.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    peer.sent();
    let log = PeerLog::new(&peer);
    for (index, change) in changes.into_iter().enumerate() {
        let mut observed = stored.clone();
        change(&mut observed.result.agent_digest);
        let result = require_current_result(log.logs(), &current, &observed, &mut scope).await;
        if index == 0 {
            assert!(result.is_ok());
        } else {
            assert!(matches!(
                result,
                Err(TransactionLogError::Domain(SandboxStoreError::Conflict))
            ));
        }
    }
    assert!(peer.sent().is_empty(), "the retained Agent needs no read");
}

#[test]
fn capacity_recovery_completion_requires_exact_retained_status_event() {
    let (_, stored, _, _, log) = completed();
    assert!(stored.result.require_logs(&stored.work, &[]).is_err());
    for variant in 0..4 {
        let mut changed = log.clone();
        match variant {
            0 => changed.seq -= 1,
            1 => changed.agent_id = layer2_core::AgentId("another".into()),
            2 => {
                changed.kind = AgentLogKind::StatusChanged {
                    from: AgentStatus::Failed,
                    to: AgentStatus::Working,
                }
            }
            _ => changed.appended_at = "2026-11-11T00:01:00Z".into(),
        }
        assert!(stored
            .result
            .require_logs(&stored.work, &[changed])
            .is_err());
    }
}

#[test]
fn a_step_key_names_its_revision() {
    assert_eq!(step_key("original", 3), "original:step:3");
    assert_eq!(step_key("other", 3), "other:step:3");
    assert_eq!(step_key("original", 4), "original:step:4");

    let (current, stored, admitted, latest, _) = completed();
    let key = &admitted.publication_key;
    let revision = stored.work.revision;
    assert_eq!(latest.publication_key, format!("{key}:step:{revision}"));
    verify_binding(&current, &stored, &admitted, &latest).unwrap();
    for wrong_key in [step_key("other", revision), step_key(key, revision + 1)] {
        let mut other = latest.clone();
        other.id = publication::identity(&other.agent_id, &other.incarnation, &wrong_key);
        other.publication_key = wrong_key;
        other.validate().unwrap();
        assert_eq!(
            verify_binding(&current, &stored, &admitted, &other),
            Err(SandboxStoreError::Conflict)
        );
    }
}

/// The answer to one read and the collections it reached. The peer holds the given rows.
async fn answered(
    rows: Vec<(&'static str, Document)>,
    refused: Option<&'static str>,
    change: impl Fn(&mut StoredRecovery),
) -> (
    Result<Option<StoredRecovery>, TransactionLogError>,
    Vec<String>,
) {
    let peer = Peer::start(move |command| {
        let collection = command.get_str("find").ok()?;
        if refused == Some(collection) {
            return Some(doc! {"ok": 0, "code": 13, "errmsg": "read refused"});
        }
        let matching = rows.iter().filter(|(at, _)| *at == collection);
        found(command, matching.map(|(_, row)| row.clone()).collect())
    })
    .await;
    let mut wanted = stored();
    change(&mut wanted);
    let mut session = peer.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    peer.sent();
    let log = PeerLog::new(&peer);
    let answer = read(
        log.logs(),
        &peer.store(),
        &agent(),
        &wanted.work.request,
        &mut scope,
    )
    .await;
    let sent = peer.sent();
    let reads = sent.iter().map(|command| command.get_str("find").unwrap());
    (answer, reads.map(str::to_owned).collect())
}

#[tokio::test]
async fn a_missing_publication_leaves_the_carrier_unresolved() {
    let carrier = || (COLLECTION, encode(&stored()).unwrap());
    let (absent, reads) = answered(vec![], None, |_| {}).await;
    assert_eq!(absent.unwrap(), None);
    assert_eq!(reads, [COLLECTION]);

    let (missing, reads) = answered(vec![carrier()], None, |_| {}).await;
    assert!(
        matches!(&missing, Err(TransactionLogError::Domain(SandboxStoreError::Unavailable(text)))
            if text.contains("unresolved")),
        "{missing:?}"
    );
    assert_eq!(reads, [COLLECTION, PUBLICATIONS]);

    let (refused, _) = answered(vec![carrier()], Some(PUBLICATIONS), |_| {}).await;
    assert!(matches!(refused, Err(TransactionLogError::Driver(error))
        if error.to_string().contains("read refused")));
}

#[tokio::test]
async fn a_carrier_answers_only_its_own_request() {
    let carrier = || (COLLECTION, encode(&stored()).unwrap());
    let later = |wanted: &mut StoredRecovery| {
        wanted.work.request.requested_at = "2026-11-11T00:01:00Z".into();
    };
    let (other, reads) = answered(vec![carrier()], None, later).await;
    assert!(matches!(
        other,
        Err(TransactionLogError::Domain(SandboxStoreError::Conflict))
    ));
    assert_eq!(reads, [COLLECTION]);
}

#[tokio::test]
async fn a_verified_receipt_still_needs_the_unchanged_agent() {
    let original = stored();
    let mut admitted = receipt(&agent(), &original);
    let rows = |admitted: &Publication| {
        vec![
            (COLLECTION, encode(&stored()).unwrap()),
            (PUBLICATIONS, serialize_to_document(admitted).unwrap()),
        ]
    };
    let (unread, reads) = answered(rows(&admitted), None, |_| {}).await;
    assert!(unread.is_err());
    assert_eq!(reads, [COLLECTION, PUBLICATIONS, "agents"]);

    admitted.result_digest.bytes[0] ^= 1;
    let (foreign, reads) = answered(rows(&admitted), None, |_| {}).await;
    assert!(foreign.is_err());
    assert_eq!(
        reads,
        [COLLECTION, PUBLICATIONS],
        "a foreign receipt is refused before the Agent is read"
    );
}

#[tokio::test]
async fn only_a_completed_result_may_prove_a_later_agent() {
    let (current, completed, ..) = completed();
    let admitted = stored();
    let mut renamed = current.clone();
    renamed.status = AgentStatus::Stopped;
    let later = |agent: &Agent| {
        let mut agent = agent.clone();
        agent.revision += 1;
        agent.conversation.last_seq += 1;
        agent
    };
    let mut earlier = current.clone();
    earlier.revision -= 1;
    let cases = [
        ("unchanged", &completed, current.clone(), true, 0),
        ("another digest", &completed, renamed, false, 0),
        ("an earlier Agent", &completed, earlier, false, 0),
        (
            "later than an admission",
            &admitted,
            later(&agent()),
            false,
            0,
        ),
        (
            "later than a completion",
            &completed,
            later(&current),
            false,
            1,
        ),
    ];
    for (case, stored, current, proved, reads) in cases {
        let peer = Peer::start(|command| found(command, vec![])).await;
        let mut session = peer.client.start_session().await.unwrap();
        let mut scope = TransactionScope::start(&mut session).await.unwrap();
        peer.sent();
        let log = PeerLog::new(&peer);
        let answer = require_current_result(log.logs(), &current, stored, &mut scope).await;
        assert_eq!(answer.is_ok(), proved, "{case}");
        let sent = peer.sent();
        let agents = |command: &Document| command.get_str("find").ok() == Some("agents");
        assert_eq!(sent.len(), reads, "{case}");
        assert!(sent.iter().all(agents), "{case}");
    }
}

/// The first seal of the fixture Agent, whose digest names the whole seal.
fn first_seal() -> Seal {
    let agent = agent();
    let incarnation = incarnation(&agent);
    let mut seal = Seal {
        id: Seal::identity(agent.id.as_str(), &incarnation, 0),
        format_version: 1,
        agent_id: agent.id.0,
        incarnation,
        ordinal: 0,
        start_seq: 1,
        end_seq: 1,
        entry_count: 1,
        encoded_bytes: 80,
        previous_seal: None,
        prefix_count: 1,
        prefix_bytes: 80,
        leaf_digests: digest::binary([5; 32]),
        seal_digest: digest::binary([0; 32]),
        digest_version: digest::VERSION.into(),
        sealing_operation: "seal".into(),
        source_format: "legacy_v1".into(),
        storage_kind: "mongo".into(),
    };
    seal.seal_digest = seal.digest();
    seal.validate().unwrap();
    seal
}

#[tokio::test]
async fn a_receipt_after_a_seal_names_exactly_that_seal() {
    let seal = first_seal();
    let mut receipt = receipt(&agent(), &stored());
    receipt.active_ordinal = 1;
    receipt.previous_seal = Some(seal.seal_digest.clone());
    receipt.head_revision = 12;
    (receipt.expected_seq, receipt.last_seq) = (1, 2);
    let head = Head {
        agent_id: seal.agent_id.clone(),
        format_version: 1,
        incarnation: seal.incarnation.clone(),
        revision: 13,
        active_ordinal: 1,
        active_start_seq: 2,
        last_seq: 3,
        active_count: 2,
        active_bytes: 160,
        previous_seal: Some(seal.seal_digest.clone()),
        lifetime_count: 3,
        lifetime_bytes: 240,
        projection_format: 1,
        evidence_generation: "generation".into(),
        projection_through: 3,
        migration_id: MIGRATION.into(),
        required_reader: READER.into(),
    };
    let mut unsealed = receipt.clone();
    (unsealed.active_ordinal, unsealed.previous_seal) = (0, None);
    let mut ahead = receipt.clone();
    ahead.last_seq = 4;
    let mut other = seal.clone();
    other.leaf_digests = digest::binary([6; 32]);
    other.seal_digest = other.digest();
    other.validate().unwrap();
    let cases = [
        ("the named seal", &receipt, Some(&seal), true, 1),
        ("another seal", &receipt, Some(&other), false, 1),
        ("no seal", &receipt, None, false, 1),
        ("a receipt without a seal", &unsealed, Some(&seal), true, 0),
        ("a receipt past the head", &ahead, Some(&seal), false, 0),
    ];
    for (case, receipt, stored, proved, reads) in cases {
        let rows: Vec<_> = stored
            .map(|seal| serialize_to_document(seal).unwrap())
            .into_iter()
            .collect();
        let peer = Peer::start(move |command| found(command, rows.clone())).await;
        let mut session = peer.client.start_session().await.unwrap();
        let mut scope = TransactionScope::start(&mut session).await.unwrap();
        peer.sent();
        let log = PeerLog::new(&peer);
        let answer = require_source(log.logs(), &head, receipt, &mut scope).await;
        let refused = matches!(
            answer,
            Err(TransactionLogError::Domain(SandboxStoreError::Conflict))
        );
        assert_eq!((answer.is_ok(), refused), (proved, !proved), "{case}");
        let sent = peer.sent();
        assert_eq!(sent.len(), reads, "{case}");
        for command in &sent {
            assert_eq!(command.get_str("find").ok(), Some(SEGMENTS));
            let filter = command.get_document("filter").unwrap();
            assert_eq!(filter, &doc! {"_id": &seal.id});
        }
    }
}

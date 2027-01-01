use super::{
    agent_log_legacy_proof::LentStore,
    agent_startup_claim::admitted,
    scripted_server::{accepted, found, server},
    startup_open_codec::{claim, historical_skill, payload},
};
use cma_core_store::{
    agent_log_codec::{log_document, log_id},
    agent_log_segments::{
        startup_failure::{
            notice::{
                evidence::{
                    matches_startup_record, notice_log_matches, rules::*,
                    starting_agent_for_failed_readback, startup_revision_filter,
                },
                NOTICE,
            },
            projection::classification::ApplyError,
        },
        transaction_scope::TransactionScope,
    },
    sandbox_storage::agent_records::agent_document,
    startup_open::{startup_open_provenance, RESOLVED_SKILLS},
};
use layer2_core::{
    profiles::content_digest,
    sandbox::{
        store::{AgentStartupClaim, SandboxStoreError},
        Agent, AgentLogEntry, AgentLogKind,
    },
};
use mongodb::bson::{doc, serialize_to_bson, Bson, Document};

const LARGEST: u64 = i64::MAX as u64;

/// A claim with the row of its Agent after the notice of the same startup.
fn noticed() -> (AgentStartupClaim, Agent, Document) {
    let mut claim = claim();
    claim.agent.revision = 7;
    claim.agent.conversation.last_seq = 3;
    let mut current = claim.agent.clone();
    current.revision = 8;
    current.conversation.last_seq = 4;
    current.updated_at = "2026-09-05T00:00:09Z".into();
    let open = payload(&claim);
    let row = doc! {
        "revision": 8_i64, "last_seq": 4_i64, "last": 4_i64,
        "startup_open_payload": serialize_to_bson(&open).unwrap(),
        NOTICE: {
            "operation_id": "start-test", "originating_fence": 1_i64,
            "open_payload_sha256": content_digest(&open).unwrap(),
            "prior_revision": 7_i64, "revision": 8_i64, "log_head": 4_i64,
        },
    };
    (claim, current, row)
}

fn matches(
    row: &Document,
    current: &Agent,
    claim: &AgentStartupClaim,
) -> Result<bool, SandboxStoreError> {
    matches_startup_record(row, current, claim, |_, _| Ok::<_, ()>(()))
}

#[test]
fn a_notice_filter_names_the_next_numbers() {
    let (mut claim, ..) = noticed();
    assert_eq!(
        startup_revision_filter(&claim).unwrap(),
        [
            doc! {"revision": 7_i64},
            doc! {
                "revision": 8_i64, "last_seq": 4_i64,
                "startup_sign_in_notice.operation_id": "start-test",
                "startup_sign_in_notice.originating_fence": 1_i64,
                "startup_sign_in_notice.prior_revision": 7_i64,
                "startup_sign_in_notice.revision": 8_i64,
                "startup_sign_in_notice.log_head": 4_i64,
            },
        ]
    );
    let mut refusal = |revision, position| {
        claim.agent.revision = revision;
        claim.agent.conversation.last_seq = position;
        startup_revision_filter(&claim).unwrap_err()
    };
    // The revision is refused before the position.
    assert_eq!(refusal(LARGEST, LARGEST + 1), SandboxStoreError::Conflict);
    assert_eq!(refusal(7, LARGEST), SandboxStoreError::SequenceConflict);
}

#[test]
fn a_number_beyond_bson_is_refused_in_its_own_words() {
    let (claim, _, mut row) = noticed();
    let refusal = |change: fn(&mut AgentStartupClaim)| {
        let mut claim = claim.clone();
        change(&mut claim);
        startup_revision_filter(&claim).unwrap_err()
    };
    let corrupt =
        |field| SandboxStoreError::Corrupt(format!("{field} exceeds the BSON integer range"));
    assert_eq!(
        refusal(|claim| claim.agent.revision = LARGEST + 1),
        corrupt("Agent revision")
    );
    assert_eq!(
        refusal(|claim| claim.agent.conversation.last_seq = LARGEST + 1),
        corrupt("Agent log sequence")
    );
    assert_eq!(
        refusal(|claim| admitted(&mut claim.lease, Some(LARGEST + 1))),
        corrupt("Agent originating fence")
    );

    // A readback names the numbers of the notice itself.
    let digest = row.get_document(NOTICE).unwrap();
    let digest = digest.get_str("open_payload_sha256").unwrap().to_owned();
    let reservation = doc! {"open_payload_sha256": digest};
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let mut readback = |change: fn(&mut AgentStartupClaim), prior: i64| {
        let mut claim = claim.clone();
        change(&mut claim);
        let notice = row.get_document_mut(NOTICE).unwrap();
        notice.insert("prior_revision", prior);
        runtime.block_on(async {
            let (client, _) = server(|_, _| accepted()).await;
            let store = LentStore::on(client.clone(), "cma", true);
            let mut session = client.start_session().await.unwrap();
            let mut scope = TransactionScope::start(&mut session).await.unwrap();
            let read = starting_agent_for_failed_readback(
                store.logs(),
                &mut scope,
                &row,
                &claim.agent,
                &claim,
                &reservation,
            )
            .await;
            match read.unwrap_err() {
                ApplyError::Domain(error) => error,
                other => panic!("{other:?}"),
            }
        })
    };
    assert_eq!(
        readback(|claim| claim.agent.revision = LARGEST + 1, 7),
        corrupt("Agent revision")
    );
    assert_eq!(
        readback(|claim| admitted(&mut claim.lease, Some(LARGEST + 1)), 7),
        corrupt("Agent originating fence")
    );
    assert_eq!(
        readback(|claim| claim.agent.revision = LARGEST, i64::MAX),
        corrupt("Agent notice revision")
    );
    assert_eq!(
        readback(|claim| claim.agent.conversation.last_seq = LARGEST, 7),
        corrupt("Agent notice sequence")
    );
    assert_eq!(
        readback(|claim| claim.agent.conversation.last_seq = u64::MAX, 7),
        SandboxStoreError::SequenceConflict
    );
}

#[test]
fn every_fact_of_a_notice_must_match() {
    let (claim, current, row) = noticed();
    assert_eq!(matches(&row, &current, &claim), Ok(true));
    let changes: [(&str, fn(&mut Document)); 11] = [
        ("another revision", |row| {
            row.insert("revision", 9_i64);
        }),
        ("another position", |row| {
            row.insert("last_seq", 5_i64);
        }),
        ("a revision of another type", |row| {
            row.insert("revision", 8_i32);
        }),
        ("no notice", |row| {
            row.remove(NOTICE);
        }),
        ("no Open request", |row| {
            row.remove("startup_open_payload");
        }),
        ("another startup", |row| {
            notice(row, "operation_id", "other")
        }),
        ("another admitted fence", |row| {
            notice(row, "originating_fence", 2_i64)
        }),
        ("another claimed revision", |row| {
            notice(row, "prior_revision", 6_i64)
        }),
        ("another notice revision", |row| {
            notice(row, "revision", 9_i64)
        }),
        ("another notice position", |row| {
            notice(row, "log_head", 5_i64)
        }),
        ("another Open request", |row| {
            notice(row, "open_payload_sha256", "other")
        }),
    ];
    for (what, change) in changes {
        let mut row = row.clone();
        change(&mut row);
        assert_eq!(matches(&row, &current, &claim), Ok(false), "{what}");
    }
    // A damaged Open request is corrupt, but only below a notice that fits.
    let mut damaged = row.clone();
    damaged.insert("startup_open_payload", "damaged");
    assert!(matches!(
        matches(&damaged, &current, &claim),
        Err(SandboxStoreError::Corrupt(_))
    ));
    notice(&mut damaged, "log_head", 5_i64);
    assert_eq!(matches(&damaged, &current, &claim), Ok(false));
}

fn notice(row: &mut Document, field: &str, value: impl Into<Bson>) {
    row.get_document_mut(NOTICE).unwrap().insert(field, value);
}

#[test]
fn a_record_matches_its_claim_or_its_notice() {
    let (claim, mut current, row) = noticed();
    assert_eq!(matches(&doc! {}, &claim.agent, &claim), Ok(true));
    // The notice explains the numbers and the time only.
    current.title = Some("renamed".into());
    assert_eq!(matches(&row, &current, &claim), Ok(false));

    // Skills count as pinned by this startup only when the claim had none.
    let provenance = startup_open_provenance(&claim).unwrap();
    let mut pinned = claim.agent.clone();
    pinned.work.resolved_skills = Some(vec![historical_skill()]);
    let row = doc! {
        (RESOLVED_SKILLS): [serialize_to_bson(&historical_skill()).unwrap()],
        "startup_open_payload": serialize_to_bson(&payload(&claim)).unwrap(),
        "startup_open_provenance": cma_kit_mongo::record_bson(&provenance).unwrap(),
    };
    assert_eq!(matches(&row, &pinned, &claim), Ok(true));
    let refused = matches_startup_record(&row, &pinned, &claim, |_, _| Err(()));
    assert_ne!(refused, Ok(true));
    let mut claimed = claim.clone();
    let mut other = historical_skill();
    other.name = Some("claimed".into());
    claimed.agent.work.resolved_skills = Some(vec![other]);
    let kept = matches_startup_record(&row, &pinned, &claimed, |_, _| -> Result<(), ()> {
        panic!("claimed skills are not compared with the pin")
    });
    assert_eq!(kept, Ok(false));
}

#[test]
fn a_notice_lies_inside_its_log() {
    for (stored, head, last, position) in [
        (Some("own"), Some(4), 4, Some(4)),
        (Some("own"), Some(1), 4, Some(1)),
        (Some("own"), Some(5), 4, None),
        (Some("own"), Some(0), 4, None),
        (Some("own"), Some(-1), u64::MAX, None),
        (Some("own"), None, 4, None),
        (Some("other"), Some(4), 4, None),
        (None, Some(4), 4, None),
    ] {
        assert_eq!(notice_position(stored, "own", head, last), position);
    }
}

fn sign_in(code: &str) -> AgentLogKind {
    AgentLogKind::SignInRequired {
        url: "https://example.test/sign-in".into(),
        code: Some(code.into()),
        message: None,
    }
}

/// The stored row of an Agent whose log has no segments.
fn legacy_row(agent: &Agent) -> Document {
    let mut row = agent_document(agent).unwrap();
    // The fixture reads the Agent by the end of its log.
    row.insert("last", agent.conversation.last_seq as i64);
    row
}

/// Read the notice back from a legacy log that holds this row at the end.
async fn recorded(row: AgentLogEntry, expected: &str) -> (bool, Vec<Document>) {
    let stored = log_document(&row).unwrap();
    let mut agent = claim().agent;
    agent.conversation.last_seq = 4;
    let stored_agent = legacy_row(&agent);
    let (client, commands) = server(move |name, command| match name {
        "find" if matches!(command.get_str("find"), Ok("agents")) => found([stored_agent.clone()]),
        "find" => found([stored.clone()]),
        _ => accepted(),
    })
    .await;
    let store = LentStore::on(client.clone(), "cma", true);
    let mut session = client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    let witness = doc! {"notice_sha256": expected, "log_head": 4_i64};
    let matches = notice_log_matches(store.logs(), &mut scope, &agent, &witness, expected)
        .await
        .unwrap();
    let sent = commands.lock().unwrap().clone();
    let reads = sent.into_iter().filter(|sent| {
        sent.get_str("find")
            .is_ok_and(|name| name == "agents" || name == "agent_log")
    });
    (matches, reads.collect())
}

#[tokio::test]
async fn only_the_sign_in_row_records_a_notice() {
    let entry = |seq, kind| AgentLogEntry {
        agent_id: claim().agent.id,
        seq,
        appended_at: "2026-09-05T00:00:09Z".into(),
        kind,
    };
    let digest = content_digest(&sign_in("own")).unwrap();
    let (matches, reads) = recorded(entry(4, sign_in("own")), &digest).await;
    assert!(matches);
    // The Agent is read before the row of a legacy log, by the ID of that row.
    assert_eq!(reads.len(), 2);
    let filter = reads[1].get_document("filter").unwrap();
    assert_eq!(filter, &doc! {"_id": log_id(&claim().agent.id, 4)});
    assert!(!recorded(entry(4, sign_in("other")), &digest).await.0);

    let digest = || Ok::<_, ()>("own".to_owned());
    let unread = || -> Result<String, ()> { panic!("a foreign row is not digested") };
    let own = ("agent", "agent");
    assert_eq!(
        notice_is_recorded(own, (4, 4), true, "own", digest),
        Ok(true)
    );
    assert_eq!(
        notice_is_recorded(own, (4, 4), true, "other", digest),
        Ok(false)
    );
    assert_eq!(
        notice_is_recorded(own, (3, 4), true, "own", unread),
        Ok(false)
    );
    assert_eq!(
        notice_is_recorded(own, (4, 4), false, "own", unread),
        Ok(false)
    );
    let foreign = ("other", "agent");
    assert_eq!(
        notice_is_recorded(foreign, (4, 4), true, "own", unread),
        Ok(false)
    );
    assert_eq!(
        notice_is_recorded(own, (4, 4), true, "own", || Err::<String, _>(5)),
        Err(5)
    );
}

#[tokio::test]
async fn a_readback_continues_only_at_its_own_notice() {
    let (claim, persisted, mut row) = noticed();
    let digest = content_digest(&sign_in("own")).unwrap();
    notice(&mut row, "notice_sha256", digest);
    let witness = row.get_document(NOTICE).unwrap();
    let open = witness.get_str("open_payload_sha256").unwrap();
    let reservation = doc! {"open_payload_sha256": open};
    let stored = log_document(&AgentLogEntry {
        agent_id: claim.agent.id.clone(),
        seq: 4,
        appended_at: "2026-09-05T00:00:09Z".into(),
        kind: sign_in("own"),
    })
    .unwrap();
    let stored_agent = legacy_row(&persisted);
    let (client, _) = server(move |name, command| match name {
        "find" if matches!(command.get_str("find"), Ok("agents")) => found([stored_agent.clone()]),
        "find" => found([stored.clone()]),
        _ => accepted(),
    })
    .await;
    let store = LentStore::on(client.clone(), "cma", true);
    let mut session = client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();

    let changes: [(&str, fn(&mut Document, &mut Document)); 10] = [
        ("next", |_, _| {}),
        ("claimed", |row, _| {
            row.remove(NOTICE);
        }),
        ("claimed", |row, _| notice(row, "operation_id", "other")),
        ("claimed", |row, _| notice(row, "prior_revision", 6_i64)),
        ("corrupt", |_, reservation| {
            reservation.remove("open_payload_sha256");
        }),
        ("conflict", |row, _| {
            notice(row, "open_payload_sha256", "other")
        }),
        ("conflict", |row, _| notice(row, "originating_fence", 2_i64)),
        ("conflict", |row, _| notice(row, "revision", 9_i64)),
        ("conflict", |row, _| notice(row, "log_head", 3_i64)),
        ("conflict", |row, _| notice(row, "notice_sha256", "other")),
    ];
    for (index, (expected, change)) in changes.into_iter().enumerate() {
        let (mut row, mut reservation) = (row.clone(), reservation.clone());
        change(&mut row, &mut reservation);
        let read = starting_agent_for_failed_readback(
            store.logs(),
            &mut scope,
            &row,
            &persisted,
            &claim,
            &reservation,
        )
        .await;
        let seen = match read {
            Ok(agent) if agent == claim.agent => "claimed",
            Ok(agent) => {
                let mut next = claim.agent.clone();
                next.revision = 8;
                next.conversation.last_seq = 4;
                assert_eq!(agent, next);
                "next"
            }
            Err(ApplyError::Domain(SandboxStoreError::Conflict)) => "conflict",
            Err(ApplyError::Domain(SandboxStoreError::Corrupt(_))) => "corrupt",
            Err(other) => panic!("{other:?}"),
        };
        assert_eq!(seen, expected, "case {index}");
    }
}

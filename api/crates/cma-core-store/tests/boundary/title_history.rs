//! An Agent that changed after its startup claim, with the real claim and log entries of a legacy log.
use super::{
    agent_log_events::every_event,
    agent_reuse_history::legacy_row,
    history_log::{damage, damaged_row, HistoryLog},
    mongo_peer::Peer,
    startup_open_codec,
};
use cma_core_store::{
    agent_log_codec::read_entry,
    agent_log_segments::TransactionLogError,
    agent_log_storage::scan_telemetry::ScanCaller,
    agent_worker_transaction::title_history::{logged_title, matches, rules::*, TitleHistoryError},
    startup_open::{startup_open_provenance, RESOLVED_SKILLS},
};
use layer2_core::{
    ids::AgentId,
    profiles::SkillRef,
    sandbox::{
        store::{AgentStartupClaim, MAX_PAGE_SIZE},
        Agent, AgentLogEntry, AgentLogKind, AgentStatus, ResolvedAgentSkill,
    },
};
use mongodb::bson::{doc, serialize_to_bson, Document};

const LATER: &str = "2026-12-31T10:00:00Z";
const EARLIER: &str = "2026-12-31T09:00:00Z";

fn valid(_: &[SkillRef], _: &[ResolvedAgentSkill]) -> Result<(), &'static str> {
    Ok(())
}

/// A claim at the third entry and the seventh revision.
fn claim() -> AgentStartupClaim {
    let mut claim = startup_open_codec::claim();
    claim.agent.revision = 7;
    claim.agent.conversation.last_seq = 3;
    claim
}

/// The claimed Agent after two owner titles.
fn titled(claim: &AgentStartupClaim) -> Agent {
    let mut agent = claim.agent.clone();
    agent.revision = 9;
    agent.conversation.last_seq = 5;
    agent.title = Some("Second".into());
    agent.updated_at = LATER.into();
    agent
}

/// One title entry of the fixture Agent.
pub(super) fn title(seq: u64, title: &str, source: &str, at: &str) -> AgentLogEntry {
    AgentLogEntry {
        agent_id: AgentId("agt_fixture".into()),
        seq,
        appended_at: at.into(),
        kind: AgentLogKind::TitleSet {
            title: title.into(),
            source: source.into(),
        },
    }
}

fn history() -> Vec<AgentLogEntry> {
    vec![
        title(3, "Old", "generated", EARLIER),
        title(4, "First", "user", EARLIER),
        title(5, "Second", "user", LATER),
    ]
}

/// The row of an Agent without segments.
fn legacy() -> Document {
    doc! {"document_schema_version": 1_i64}
}

/// Compare one Agent with the claim and return the answer with the scans of the log.
async fn compare(
    row: &Document,
    agent: &Agent,
    claim: &AgentStartupClaim,
    log: Result<Vec<AgentLogEntry>, TransactionLogError>,
) -> (
    Result<bool, TitleHistoryError>,
    Vec<(ScanCaller, String, u64, &'static str)>,
) {
    let peer = Peer::start(|_| None).await;
    // The log of an Agent starts with its first entry. The claim has read these two before.
    let first = [1, 2].map(|seq| title(seq, "Older", "generated", EARLIER));
    let log = log.map(|log| first.into_iter().chain(log).collect());
    peer.agent(legacy_row(agent));
    let store = HistoryLog::new(&peer, log);
    let mut session = peer.client.start_session().await.unwrap();
    let answer = matches(store.logs(), row, agent, claim, valid, &mut session).await;
    assert!(
        peer.sent().is_empty(),
        "only the scan reads a legacy log, and damage is only reported"
    );
    (answer, store.scans())
}

#[test]
fn only_one_revision_for_each_entry_continues_the_claim() {
    let span = |after, through, claimed, current| TitleSpan {
        after,
        through,
        claimed,
        current,
    };
    for (case, span, same_first, expected) in [
        ("two entries", span(3, 5, 7, 9), true, true),
        ("another first message", span(3, 5, 7, 9), false, false),
        ("no entry", span(3, 3, 7, 7), true, false),
        ("a shorter log", span(5, 3, 7, 5), true, false),
        (
            "a revision without an entry",
            span(3, 5, 7, 10),
            true,
            false,
        ),
        ("an entry without a revision", span(3, 5, 7, 8), true, false),
        ("an older revision", span(3, 5, 9, 7), true, false),
        (
            "the whole range",
            span(0, u64::MAX, 0, u64::MAX),
            true,
            true,
        ),
    ] {
        assert_eq!(advanced_by_entries(span, same_first), expected, "{case}");
    }
}

#[test]
fn only_a_matching_new_pin_is_taken_over() {
    assert!(takes_new_pin(true, true));
    assert!(!takes_new_pin(true, false));
    assert!(!takes_new_pin(false, true));
    assert!(!takes_new_pin(false, false));
}

#[test]
fn pages_reach_the_end_of_the_log() {
    for (cursor, through, size, next) in [
        (3, 104, 100, Some(103)),
        (103, 104, 100, None),
        (3, 103, 100, None),
        (0, u64::MAX, u16::MAX, Some(65_535)),
        (u64::MAX - 1, u64::MAX, 100, None),
    ] {
        assert_eq!(next_page(cursor, through, size), next);
    }
}

#[test]
fn only_a_title_event_has_a_title() {
    let mut titles = 0;
    for (name, kind) in every_event() {
        let entry = AgentLogEntry {
            agent_id: AgentId("agt_other".into()),
            seq: 42,
            appended_at: LATER.into(),
            kind,
        };
        let logged = logged_title(&entry);
        assert_eq!(
            (logged.seq, logged.agent, logged.appended_at),
            (42, "agt_other", LATER)
        );
        match &entry.kind {
            AgentLogKind::TitleSet { title, source } => {
                assert_ne!(title, source, "a swap must be visible");
                assert_eq!(logged.title, Some((title.as_str(), source.as_str())));
                titles += 1;
            }
            _ => assert_eq!(logged.title, None, "{name}"),
        }
    }
    assert_eq!(titles, 1);
}

#[tokio::test]
async fn only_owner_titles_follow_the_claim() {
    let claim = claim();
    let agent = titled(&claim);
    let changed = |change: fn(&mut Vec<AgentLogEntry>)| {
        let mut log = history();
        change(&mut log);
        log
    };
    for (case, log, expected) in [
        ("two owner titles", history(), true),
        (
            "an earlier title keeps its own text and time",
            changed(|log| log[1] = title(4, "Another", "user", LATER)),
            true,
        ),
        (
            "an entry of the claim is not judged",
            changed(|log| log[0].agent_id = AgentId("agt_other".into())),
            true,
        ),
        (
            "a generated title",
            changed(|log| log[1] = title(4, "First", "generated", EARLIER)),
            false,
        ),
        (
            "a fallback at the end",
            changed(|log| log[2] = title(5, "Second", "fallback", LATER)),
            false,
        ),
        (
            "another last title",
            changed(|log| log[2] = title(5, "First", "user", LATER)),
            false,
        ),
        (
            "another last time",
            changed(|log| log[2] = title(5, "Second", "user", EARLIER)),
            false,
        ),
        (
            "an entry of another Agent",
            changed(|log| log[1].agent_id = AgentId("agt_other".into())),
            false,
        ),
        (
            "an entry that is no title",
            changed(|log| {
                log[1].kind = AgentLogKind::Stopped {
                    reason: "owner".into(),
                }
            }),
            false,
        ),
    ] {
        let (answer, scans) = compare(&legacy(), &agent, &claim, Ok(log)).await;
        assert_eq!(answer.unwrap(), expected, "{case}");
        let scan = (ScanCaller::Other, "agt_fixture".into(), 5, "transaction");
        assert_eq!(scans, [scan], "{case}");
    }

    let mut untitled = agent.clone();
    untitled.title = None;
    let (answer, _) = compare(&legacy(), &untitled, &claim, Ok(history())).await;
    assert!(!answer.unwrap(), "the last title must be shown");
}

#[tokio::test]
async fn one_bad_title_anywhere_refuses_a_history_of_more_than_one_page() {
    let claim = claim();
    let page_end = 3 + u64::from(MAX_PAGE_SIZE);
    let last = page_end + 50;
    let mut agent = titled(&claim);
    agent.revision = last + 4;
    agent.conversation.last_seq = last;
    for (bad, expected) in [
        (None, true),
        (Some(4), false),
        (Some(page_end), false),
        (Some(page_end + 1), false),
        (Some(last), false),
    ] {
        let log: Vec<_> = (4..=last)
            .map(|seq| {
                let source = if bad == Some(seq) {
                    "generated"
                } else {
                    "user"
                };
                if seq == last {
                    title(seq, "Second", source, LATER)
                } else {
                    title(seq, "First", source, EARLIER)
                }
            })
            .collect();

        // The pages of a segmented log go on with the answer of the page before.
        let span = TitleSpan {
            after: 3,
            through: last,
            claimed: 7,
            current: agent.revision,
        };
        let now = TitledAgent {
            agent: agent.id.as_str(),
            title: agent.title.as_deref(),
            updated_at: &agent.updated_at,
        };
        let (mut titles_only, mut page, mut read) = (true, Some(span.after), 0);
        while let Some(after) = page {
            let end = after + u64::from(MAX_PAGE_SIZE);
            for entry in log
                .iter()
                .filter(|entry| after < entry.seq && entry.seq <= end)
            {
                titles_only = title_entry(titles_only, span, now, "user", logged_title(entry));
                read += 1;
            }
            page = next_page(after, last, MAX_PAGE_SIZE);
        }
        assert_eq!((titles_only, read), (expected, log.len()), "{bad:?}");

        // The claim has read the third entry too, and a log has no gap.
        let mut stored = vec![title(3, "Old", "generated", EARLIER)];
        stored.extend(log);
        let (answer, _) = compare(&legacy(), &agent, &claim, Ok(stored)).await;
        assert_eq!(answer.unwrap(), expected, "{bad:?}");
    }
}

#[tokio::test]
async fn another_change_is_refused_before_the_log_is_read() {
    let claim = claim();
    let changes: [(&str, fn(&mut Agent)); 5] = [
        ("one revision more", |agent| agent.revision += 1),
        ("no new entry", |agent| {
            agent.conversation.last_seq = 3;
            agent.revision = 7;
        }),
        ("status", |agent| agent.status = AgentStatus::Failed),
        ("another creation", |agent| {
            agent.creation_key = "another-creation".into()
        }),
        ("a generation", |agent| {
            agent.conversation.runtime_generation = Some(5)
        }),
    ];
    for (case, change) in changes {
        let mut agent = titled(&claim);
        change(&mut agent);
        let (answer, scans) = compare(&legacy(), &agent, &claim, Ok(history())).await;
        assert!(!answer.unwrap(), "{case}");
        assert!(scans.is_empty(), "{case}");
    }
}

#[tokio::test]
async fn a_new_skill_pin_needs_its_own_stored_payload() {
    let claim = claim();
    let mut agent = titled(&claim);
    agent.work.resolved_skills = Some(vec![startup_open_codec::historical_skill()]);
    let provenance = startup_open_provenance(&claim).unwrap();
    let pinned = doc! {
        "document_schema_version": 1_i64,
        (RESOLVED_SKILLS): [serialize_to_bson(&startup_open_codec::historical_skill()).unwrap()],
        "startup_open_payload": serialize_to_bson(&startup_open_codec::payload(&claim)).unwrap(),
        "startup_open_provenance": cma_kit_mongo::record_bson(&provenance).unwrap(),
    };
    let (answer, scans) = compare(&pinned, &agent, &claim, Ok(history())).await;
    assert!(answer.unwrap());
    assert_eq!(scans.len(), 1);

    let (answer, scans) = compare(&legacy(), &agent, &claim, Ok(history())).await;
    assert!(!answer.unwrap(), "skills without a stored pin are a change");
    assert!(scans.is_empty());

    let mut resolved = claim.clone();
    resolved.agent.work.resolved_skills = Some(vec![]);
    let (answer, scans) = compare(&pinned, &agent, &resolved, Ok(history())).await;
    assert!(!answer.unwrap(), "claimed skills are never replaced");
    assert!(scans.is_empty());
}

#[tokio::test]
async fn a_failed_read_keeps_its_kind_and_text() {
    let claim = claim();
    let agent = titled(&claim);
    let refusal = read_entry(&damaged_row()).unwrap_err().to_string();
    let (answer, scans) = compare(&legacy(), &agent, &claim, Err(damage())).await;
    assert!(matches!(answer, Err(TitleHistoryError::Invalid(text)) if text == refusal));
    assert_eq!(scans.len(), 1);
    let driver = super::store_errors::driver_error("no answer");
    let (answer, _) = compare(
        &legacy(),
        &agent,
        &claim,
        Err(TransactionLogError::Driver(driver)),
    )
    .await;
    assert!(
        matches!(answer, Err(TitleHistoryError::Driver(error)) if error.to_string().contains("no answer"))
    );

    // A row with only a part of the segmented fields is refused before either reader starts.
    let broken = doc! { "agent_log_format": "segmented_v1" };
    let (answer, scans) = compare(&broken, &agent, &claim, Ok(history())).await;
    assert!(matches!(answer, Err(TitleHistoryError::Invalid(_))));
    assert!(scans.is_empty());
}

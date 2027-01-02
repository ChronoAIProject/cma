use cma_core_store::agent_worker_transaction::contention::{
    backoff, diagnose, diagnose_write_conflict, exhausted,
    rules::{
        elapsed_milliseconds, publication_refusal, publication_reported, retry_waits,
        write_conflict, PublicationFailure, RefusalSource,
    },
};

use layer2_core::sandbox::store::{AgentWorkMutation, SandboxStoreError};
use mongodb::{
    bson::{deserialize_from_document, doc},
    error::{Error, ErrorKind},
};

#[test]
fn a_conflict_names_its_own_check() {
    let lease = |lease_held| RefusalSource::Validation { lease_held };
    assert_eq!(
        publication_refusal(true, RefusalSource::OwnerAuthority),
        Some(PublicationFailure::OwnerAuthorityRefused)
    );
    assert_eq!(
        publication_refusal(true, lease(false)),
        Some(PublicationFailure::WorkLeaseChanged)
    );
    assert_eq!(publication_refusal(true, lease(true)), None);
    for source in [RefusalSource::OwnerAuthority, lease(false), lease(true)] {
        assert_eq!(publication_refusal(false, source), None);
    }
}

#[test]
fn only_repeated_or_slow_publications_wait_and_report() {
    assert!(write_conflict(Some(112)));
    assert!(!write_conflict(Some(11_000)) && !write_conflict(None));
    assert!(!retry_waits(0) && retry_waits(1) && retry_waits(usize::MAX));
    assert!(!publication_reported(99, 1) && !publication_reported(0, 0));
    assert!(publication_reported(100, 1) && publication_reported(0, 2));
}

#[tokio::test(start_paused = true)]
async fn each_retry_waits_its_base_delay_and_at_most_fifteen_milliseconds_more() {
    let started = tokio::time::Instant::now();
    backoff(0, 7).await;
    assert_eq!(started.elapsed(), std::time::Duration::ZERO);
    // The base delay is 10, 20, 40 and then 80 ms. The timer may round up by 1 ms.
    for (attempt, base) in [(1, 10), (2, 20), (3, 40), (4, 80), (9, 80)] {
        for jitter in 0..32 {
            let started = tokio::time::Instant::now();
            backoff(attempt, jitter).await;
            let waited = started.elapsed().as_millis();
            assert!(
                (base..=base + 16).contains(&waited),
                "{attempt} {jitter} {waited}"
            );
        }
    }
}

#[derive(Clone, Default)]
struct Lines(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Lines {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn boundary_lines_name_the_failure_without_identities() {
    let agent = super::retained_decisions::agent();
    let mutation = AgentWorkMutation {
        expected_agent_revision: agent.revision,
        holder: "worker".into(),
        fence: 9,
        agent,
        worktree: None,
        appended_at: "2026-09-05T00:31:00Z".into(),
        sandbox_event: None,
        agent_logs: vec![],
    };
    let command = |code: i32| {
        let failure = deserialize_from_document(doc! {
            "code": code, "codeName": "Synthetic", "errmsg": "private driver text",
        })
        .unwrap();
        Error::from(ErrorKind::Command(failure))
    };
    let lines = Lines::default();
    let sink = lines.clone();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .without_time()
        .with_writer(move || sink.clone())
        .finish();
    let _subscriber = tracing::subscriber::set_default(subscriber);

    for failure in [
        PublicationFailure::OwnerAuthorityRefused,
        PublicationFailure::WorkLeaseChanged,
        PublicationFailure::UnknownCommit,
    ] {
        diagnose(&mutation, failure);
    }
    diagnose_write_conflict(&mutation, &command(112));
    diagnose_write_conflict(&mutation, &command(11_000));
    let spent = exhausted(&mutation, Some(&command(112)));
    assert_eq!(spent, SandboxStoreError::Conflict);
    assert_eq!(exhausted(&mutation, None), SandboxStoreError::Conflict);

    let text = String::from_utf8(lines.0.lock().unwrap().clone()).unwrap();
    assert!(!text.contains("private driver text"));
    let fields: Vec<serde_json::Value> = text
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap()["fields"].take())
        .collect();
    let named: Vec<_> = fields.iter().map(|line| line["failure"].as_str()).collect();
    assert_eq!(
        named,
        [
            Some("owner_authority_refused"),
            Some("work_lease_changed"),
            Some("unknown_commit"),
            Some("known_aborted_cas"),
            None,
            None,
        ]
    );
    for line in &fields[..4] {
        assert!(!line.to_string().contains("agt_fixture"));
    }
    assert_eq!(fields[4]["driver_code"], 112);
    assert!(fields[5].get("driver_code").is_none());
}

#[test]
fn a_long_time_stays_at_the_largest_number() {
    assert_eq!(elapsed_milliseconds(1_500), 1_500);
    assert_eq!(elapsed_milliseconds(u128::from(u64::MAX)), u64::MAX);
    assert_eq!(elapsed_milliseconds(u128::from(u64::MAX) + 1), u64::MAX);
}

#[test]
fn failure_labels_keep_their_names() {
    use cma_core_store::agent_worker_transaction::contention::rules::failure_label;

    for (value, name) in [
        (PublicationFailure::KnownAbortedCas, "known_aborted_cas"),
        (
            PublicationFailure::OwnerAuthorityRefused,
            "owner_authority_refused",
        ),
        (PublicationFailure::WorkLeaseChanged, "work_lease_changed"),
        (PublicationFailure::UnknownCommit, "unknown_commit"),
    ] {
        assert_eq!(failure_label(value), name);
    }
}

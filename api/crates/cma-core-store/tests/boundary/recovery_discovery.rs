use cma_core_store::agent_capacity_recovery::{
    discovery::rules::{
        agent_candidate, agent_candidate_follows, agent_lookup_accepted, agent_page_bytes,
        candidate_due, candidate_identity, page_has_room, position_advances, seek_accepted,
        stream_fields, CandidateRequest, CandidateRow, SeekPoint, Stream,
    },
    presence::rules::collection_listed,
};

const EARLIER: &[u8] = b"2026-11-10T23:59:59Z";
const NOW: &[u8] = b"2026-11-11T00:00:00Z";

fn stored() -> (CandidateRequest<'static>, CandidateRow<'static>) {
    (
        CandidateRequest {
            key: "key",
            agent: "agent",
        },
        CandidateRow {
            format: Some(2),
            key: Some("key"),
            agent: Some("agent"),
            phase: Some("admitted"),
            revision: Some(1),
        },
    )
}

#[test]
fn a_collection_is_found_only_by_its_exact_name() {
    assert!(collection_listed(&["agents", "work"], "work"));
    assert!(!collection_listed(&["agents", "works"], "work"));
    assert!(!collection_listed(&[], "work"));
}

#[test]
fn a_page_continues_only_its_own_stream() {
    assert_eq!(
        stream_fields(Stream::Admitted),
        ("admitted", "work.ready_at", "agent_capacity_recovery_due")
    );
    assert_eq!(
        stream_fields(Stream::ExpiredLease),
        (
            "attaching",
            "work.lease.expires_at",
            "agent_capacity_recovery_expired"
        )
    );
    let key = format!("capacity-recovery:{}", "a".repeat(64));
    let point = SeekPoint {
        stream: Stream::Admitted,
        at_seconds: Some(1),
        key: key.as_bytes(),
    };
    assert!(seek_accepted(Some(1), Stream::Admitted, None));
    assert!(seek_accepted(Some(1), Stream::Admitted, Some(point)));
    assert!(!seek_accepted(None, Stream::Admitted, Some(point)));
    assert!(!seek_accepted(Some(1), Stream::ExpiredLease, Some(point)));
    let upper = key.replace('a', "A");
    for refused in [
        SeekPoint {
            at_seconds: None,
            ..point
        },
        SeekPoint {
            key: &key.as_bytes()[..81],
            ..point
        },
        SeekPoint {
            key: upper.as_bytes(),
            ..point
        },
    ] {
        assert!(!seek_accepted(Some(1), Stream::Admitted, Some(refused)));
    }
}

#[test]
fn a_candidate_names_its_own_request() {
    let (request, row) = stored();
    let due = |row: &CandidateRow<'_>, at, seconds| {
        candidate_due(&request, row, "admitted", at, seconds, NOW)
    };
    assert!(candidate_identity(&request, &row));
    assert!(due(&row, NOW, Some(1)) && due(&row, EARLIER, Some(1)));
    assert!(!due(&row, b"2026-11-11T00:00:01Z", Some(1)));
    assert!(!due(&row, NOW, None));
    assert!(agent_candidate("agent", &request, &row));
    assert!(!agent_candidate("another", &request, &row));
    for refused in [
        CandidateRow {
            format: Some(1),
            ..row
        },
        CandidateRow { key: None, ..row },
        CandidateRow {
            agent: Some("another"),
            ..row
        },
        CandidateRow {
            revision: Some(0),
            ..row
        },
        CandidateRow {
            revision: None,
            ..row
        },
    ] {
        assert!(!candidate_identity(&request, &refused));
        assert!(!due(&refused, NOW, Some(1)));
        assert!(!agent_candidate("agent", &request, &refused));
    }
    for (phase, listed) in [
        (Some("attaching"), true),
        (Some("completed"), true),
        (Some("superseded"), true),
        (Some("Admitted"), false),
        (None, false),
    ] {
        let row = CandidateRow { phase, ..row };
        assert!(!due(&row, NOW, Some(1)));
        assert_eq!(agent_candidate("agent", &request, &row), listed);
    }
}

#[test]
fn positions_never_repeat_or_go_back() {
    assert!(position_advances(None, NOW, b"a"));
    assert!(position_advances(Some((EARLIER, b"b")), NOW, b"a"));
    assert!(position_advances(Some((NOW, b"a")), NOW, b"b"));
    for (at, key) in [(NOW, b"b"), (NOW, b"a"), (EARLIER, b"c")] {
        assert!(!position_advances(Some((NOW, b"b")), at, key));
    }
}

#[test]
fn one_agent_lookup_stays_bounded() {
    assert!(page_has_room(0) && page_has_room(31) && !page_has_room(32));
    assert!(agent_lookup_accepted(b"a") && agent_lookup_accepted(&[b'a'; 512]));
    assert!(!agent_lookup_accepted(b"") && !agent_lookup_accepted(&[b'a'; 513]));
    assert_eq!(agent_page_bytes(100, 28), Some(128));
    assert_eq!(agent_page_bytes(131_071, 1), Some(131_072));
    assert_eq!(agent_page_bytes(131_072, 1), None);
    assert_eq!(agent_page_bytes(usize::MAX, 1), None);
}

#[test]
fn each_query_is_measured_under_its_own_phase() {
    use cma_core_store::agent_capacity_recovery::{
        discovery::rules::query_phase, observations::rules::Phase,
    };

    assert_eq!(query_phase(Stream::Admitted), Phase::AdmittedQuery);
    assert_eq!(query_phase(Stream::ExpiredLease), Phase::ExpiredQuery);
}

#[test]
fn a_page_goes_on_only_with_the_next_request_of_its_agent() {
    let (request, row) = stored();
    let follows = |agent, previous: Option<&str>, key: &str| {
        let previous = previous.map(str::as_bytes);
        agent_candidate_follows(agent, &request, &row, previous, key.as_bytes())
    };
    assert!(follows("agent", None, "a"));
    assert!(follows("agent", Some("a"), "b"));
    assert!(!follows("agent", Some("b"), "a"));
    assert!(!follows("agent", Some("b"), "b"));
    assert!(!follows("another", Some("a"), "b"));
}

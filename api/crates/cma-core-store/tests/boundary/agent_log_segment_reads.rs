use super::agent_log_legacy_proof::{agent_at, UnansweredStore};
use cma_core_store::{
    agent_log_segment_reads::{
        is_capacity_refusal, output_source, page, projected_transcript, projected_usage,
        range_transaction, range_with_snapshot, reply_preview, rules::*, selected, transcript,
        transcript_format, transcript_page, AnswerReader, LegacyOpeningReads,
    },
    agent_log_segments::{
        answer,
        answer::rules::{MessageEvidence, MessageRole},
        capture::CaptureMode,
        log_store::SegmentLogStore,
        transcript_materialize::header::Ending,
        TransactionLogError,
    },
};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{
    store::SandboxStoreError, Agent, AgentLogEntry, AgentLogKind, AgentReplyPreview,
    AgentTranscriptPage, AgentTranscriptPageRequest, AgentUsageReading,
};
use mongodb::ClientSession;

impl LegacyOpeningReads for UnansweredStore {
    fn legacy_usage<'a>(
        &'a self,
        _: &'a Agent,
        _: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<Option<AgentUsageReading>, SandboxStoreError>> {
        Box::pin(async { unreachable!("an unanswered Agent read comes first") })
    }
    fn legacy_page<'a>(
        &'a self,
        _: &'a Agent,
        _: &'a mut ClientSession,
        _: &'a AgentTranscriptPageRequest,
        _: u64,
    ) -> BoxFuture<'a, Result<Option<AgentTranscriptPage>, SandboxStoreError>> {
        Box::pin(async { unreachable!("an unanswered Agent read comes first") })
    }
    fn legacy_export<'a>(
        &'a self,
        _: &'a Agent,
        _: &'a mut ClientSession,
        _: &'a AgentTranscriptPageRequest,
    ) -> BoxFuture<'a, Result<Option<AgentTranscriptPage>, SandboxStoreError>> {
        Box::pin(async { unreachable!("an unanswered Agent read comes first") })
    }
}

fn refusal<T>(result: Result<T, SandboxStoreError>) -> &'static str {
    match result {
        Ok(_) => "read",
        Err(SandboxStoreError::InvalidPage) => "invalid",
        Err(SandboxStoreError::Unavailable(_)) => "unavailable",
        Err(SandboxStoreError::SequenceConflict) => "changed",
        Err(SandboxStoreError::AgentLogCapacityExceeded) => "exceeded",
        Err(_) => "other",
    }
}

fn request(through: Option<u64>, limit: u16) -> AgentTranscriptPageRequest {
    AgentTranscriptPageRequest {
        turn: through.map(|_| 1),
        after: through.map(|_| 0),
        through,
        limit,
    }
}

#[tokio::test]
async fn a_segmented_reader_refuses_before_its_snapshot() {
    let store = UnansweredStore::new(true).await;
    let agent = agent_at(4);
    for (limit, expected) in [(0, "invalid"), (201, "invalid"), (200, "unavailable")] {
        assert_eq!(
            refusal(page::read(&store, &agent, 0, limit).await),
            expected
        );
    }
    for (mode, through, limit, expected) in [
        (CaptureMode::Snapshot, None, 0, "invalid"),
        (CaptureMode::Snapshot, Some(5), 4, "changed"),
        (CaptureMode::PrivacyExport, Some(3), 4, "changed"),
        (CaptureMode::Snapshot, Some(3), 4, "unavailable"),
        (CaptureMode::PrivacyExport, Some(4), 4, "unavailable"),
    ] {
        let read = transcript_page(&store, &agent, &request(through, limit), mode).await;
        assert_eq!(refusal(read), expected);
    }
    assert_eq!(
        refusal(reply_preview::read(&store, &agent).await),
        "unavailable"
    );

    let mut session = store.client().start_session().await.unwrap();
    let read = range_transaction(&store, &agent, &mut session, 3, 2, false).await;
    assert!(matches!(
        read,
        Err(TransactionLogError::Domain(SandboxStoreError::InvalidPage))
    ));
    let read = range_transaction(&store, &agent, &mut session, 2, 3, false).await;
    assert!(matches!(read, Err(TransactionLogError::Driver(_))));
    let read = range_with_snapshot(&store, &agent, &mut session, 2, 3, true).await;
    assert_eq!(refusal(read), "unavailable");
    let read = selected(&store, &agent, &mut session, |_| true).await;
    assert_eq!(refusal(read), "unavailable");
    assert_eq!(
        refusal(transcript_format(&store, &agent, &mut session).await),
        "unavailable"
    );
    assert_eq!(
        refusal(output_source(&store, &agent, &mut session).await),
        "unavailable"
    );
    assert_eq!(
        refusal(projected_usage(&store, &agent, &mut session).await),
        "unavailable"
    );
    assert_eq!(
        refusal(projected_transcript(&store, &agent, &mut session).await),
        "unavailable"
    );
    let read = answer::read(&AnswerReader(&store), &agent, 2, &mut session).await;
    assert_eq!(refusal(read), "unavailable");
}

#[test]
fn a_full_or_expired_preview_is_unavailable() {
    let result = reply_preview::preview_result;
    assert_eq!(result(None), Ok(AgentReplyPreview::Unavailable));
    assert_eq!(
        result(Some(Err(SandboxStoreError::AgentLogCapacityExceeded))),
        Ok(AgentReplyPreview::Unavailable)
    );
    assert_eq!(
        refusal(result(Some(Err(SandboxStoreError::SequenceConflict)))),
        "changed"
    );
    let none = AgentReplyPreview::None {
        source_through_seq: 4,
    };
    assert_eq!(result(Some(Ok(none.clone()))), Ok(none));
}

#[test]
fn an_event_page_ends_before_the_row_that_does_not_fit() {
    let entry = |seq, bytes: usize| AgentLogEntry {
        agent_id: agent_at(4).id,
        seq,
        appended_at: "2026-12-31T00:00:00Z".into(),
        kind: AgentLogKind::AgentMessage {
            content: "x".repeat(bytes),
        },
    };
    let mut rows = page::EventPage::default();
    assert_eq!(rows.push(entry(1, 3 * 1024 * 1024)), Ok(true));
    assert_eq!(rows.push(entry(2, 2 * 1024 * 1024)), Ok(false));
    assert_eq!(rows.push(entry(2, 9)), Ok(true));
    assert_eq!(rows.entries.len(), 2);
    assert!(serde_json::to_vec(&rows.entries).unwrap().len() <= 4 * 1024 * 1024);
    let mut rows = page::EventPage::new();
    assert_eq!(refusal(rows.push(entry(1, 4 * 1024 * 1024))), "exceeded");
}

#[test]
fn a_page_keeps_its_rows_turns_and_bytes() {
    let agent = agent_at(4);
    let same = <Agent as PartialEq>::eq;
    assert!(admits_snapshot(&agent, &agent_at(4), same));
    assert!(!admits_snapshot(&agent, &agent_at(5), same));
    assert!(same_range_source(("agt", 9), ("agt", 9)));
    assert!(!same_range_source(("other", 9), ("agt", 9)));
    assert!(!same_range_source(("agt", 10), ("agt", 9)));
    let read = |through, limit| RangePlan::Read { through, limit };
    assert_eq!(range_plan(4, 90, 9), read(9, 5));
    assert_eq!(range_plan(9, 90, 9), read(9, 1));
    assert_eq!(range_plan(10, 90, 9), RangePlan::Conflict);
    assert_eq!(range_plan(0, 70_000, 80_000), RangePlan::Invalid);
    let history =
        |segmented: Option<&'static u8>, head| selected_history(segmented, head, 201, 200);
    assert_eq!(history(Some(&2), 201), SelectedHistory::Paged);
    assert_eq!(history(None, 201), SelectedHistory::Legacy);
    assert_eq!(history(Some(&2), 200), SelectedHistory::Conflict);
    assert_eq!(
        selected_history(Some(&2), 9, 9, 200),
        SelectedHistory::Read(&2)
    );
    assert!(retains_row(true, || false) && !retains_row(true, || true));
    assert!(!retains_row(false, || unreachable!(
        "an unselected row is not asked about"
    )));

    assert_eq!(page_row(0, 2, 98, 100), PageRow::Keep(100));
    assert_eq!(page_row(0, 2, 99, 100), PageRow::Exceeded);
    assert_eq!(page_row(1, 50, 49, 100), PageRow::Keep(100));
    assert_eq!(page_row(1, 50, 50, 100), PageRow::Full);

    assert_eq!(preview_end(None::<u8>, |_| true), PreviewEnd::Expired);
    assert_eq!(preview_end(Some(1), |_| true), PreviewEnd::Exceeded);
    assert_eq!(preview_end(Some(1), |_| false), PreviewEnd::Answered(1));
    assert_eq!(
        [0, 5, 32, 100].map(preview_rows),
        [None, Some(1), Some(1), Some(69)]
    );
    let reply = |author, sequence, turn, role| {
        let message = MessageEvidence {
            sequence,
            turn,
            role,
        };
        preview_message(author, "agt", 9, Some(message))
    };
    assert_eq!(reply("agt", 9, 4, MessageRole::Agent), Some(4));
    assert_eq!(reply("other", 9, 4, MessageRole::Agent), None);
    assert_eq!(reply("agt", 9, 4, MessageRole::Owner), None);
    assert_eq!(reply("agt", 8, 4, MessageRole::Agent), None);
    assert_eq!(reply("agt", 9, 9, MessageRole::Agent), None);
    assert_eq!(preview_message("agt", "agt", 9, None), None);
    assert!(preview_turn(4, 9, 4, Some(9), Some(10)) && preview_turn(4, 9, 4, Some(6), None));
    assert!(!preview_turn(4, 9, 4, Some(6), Some(9)) && !preview_turn(4, 9, 4, None, None));
    let end = |at, ending| {
        Some(TurnEnd {
            turn: 4,
            at,
            ending,
        })
    };
    let failed = |class| Ending::Failed { class, detail: "x" };
    assert!(preview_outcome(4, Some(4), None, None, false, 0));
    assert!(!preview_outcome(4, Some(3), None, None, false, 0));
    for (recorded, observed, completed, lost, proved) in [
        (
            end("a", Ending::Completed),
            end("a", Ending::Completed),
            true,
            0,
            true,
        ),
        (
            end("a", Ending::Completed),
            end("b", Ending::Completed),
            true,
            0,
            false,
        ),
        (
            end("a", failed("e")),
            end("a", Ending::Completed),
            true,
            2,
            true,
        ),
        (
            end("a", failed("e")),
            end("a", Ending::Completed),
            true,
            0,
            false,
        ),
        (end("a", failed("e")), end("a", failed("e")), true, 2, false),
        (end("a", failed("e")), end("a", failed("e")), false, 0, true),
        (
            end("a", failed("e")),
            end("a", failed("f")),
            false,
            0,
            false,
        ),
        (end("a", Ending::Interrupted), None, false, 0, false),
    ] {
        assert_eq!(
            preview_outcome(4, None, recorded, observed, completed, lost),
            proved
        );
    }

    assert!(visible_turn(9, 9) && !visible_turn(10, 9));
    assert_eq!(
        [Some(6), Some(12), None].map(|end| visible_end(end, 9)),
        [6, 9, 9]
    );
    let rows = |rows, owner, ending| turn_rows(rows, 3, owner, ending, 20, 200);
    assert_eq!(
        rows(193, Some(4), Some(9)),
        TurnRows::Read { end: 9, rows: 200 }
    );
    assert_eq!(rows(194, Some(4), Some(9)), TurnRows::Exceeded);
    assert_eq!(rows(0, Some(21), Some(9)), TurnRows::Corrupt);
    assert_eq!(rows(0, None, Some(2)), TurnRows::Corrupt);
    assert_eq!(turn_allowance(40, 0, 100), Some(60));
    assert_eq!(turn_allowance(40, 1, 100), Some(59));
    assert_eq!(turn_allowance(100, 1, 100), None);

    assert_eq!(page_watermark(None, 9, true), Some(9));
    assert_eq!(page_watermark(Some(8), 9, true), None);
    assert_eq!(page_watermark(Some(8), 9, false), Some(8));
    assert_eq!(page_watermark(Some(10), 9, false), None);
    let current = |last, export| {
        let stored = agent_at(last);
        page_agent(
            &stored,
            &agent,
            same,
            |agent| agent.conversation.last_seq,
            export,
        )
    };
    assert_eq!(current(4, true), PageAgent::Unchanged);
    assert_eq!(current(5, false), PageAgent::Later);
    assert_eq!(current(5, true), PageAgent::Conflict);
    assert_eq!(current(3, false), PageAgent::Conflict);
    let span = |turn, after| page_span(turn, Some(2), Some(9), 20, after, 4);
    let expected = PageSpan {
        after: 7,
        end: 9,
        through: 9,
        continued: true,
    };
    assert_eq!(span(3, Some(7)), Some(expected));
    assert!(span(3, None).is_some_and(|span| span.through == 6 && !span.continued));
    assert_eq!(
        [span(3, Some(1)), span(3, Some(9)), span(21, None)],
        [None, None, None]
    );
    assert_eq!(page_next(2, 4, 9), PageNext::Rows(6));
    assert_eq!(page_next(5, 4, 9), PageNext::Turn);
    assert_eq!(page_next(2, 0, 9), PageNext::Exceeded);
    assert!(turn_follows(3, None, 0) && turn_follows(9, Some(3), 3));
    assert!(!turn_follows(9, Some(4), 3) && !turn_follows(9, None, 3));
    assert!(last_turn(None, 0) && last_turn(Some(9), 9) && !last_turn(Some(9), 3));
}

#[test]
fn usage_comes_from_the_projection_of_a_segmented_log() {
    assert_eq!(usage_source(true), UsageSource::Captured);
    assert_eq!(usage_source(false), UsageSource::Legacy);
}

#[test]
fn only_a_full_read_is_a_capacity_refusal() {
    super::agent_log_refusals::assert_refusals(
        |refusal| is_capacity_refusal(refusal).to_string(),
        &[("AgentLogCapacityExceeded", "true")],
        "false",
    );
}

#[test]
fn a_page_measures_the_bytes_of_its_encoded_value() {
    assert_eq!(
        transcript::encoded(&"é\""),
        Ok(6),
        "encoded, not raw, bytes"
    );
    assert_eq!(transcript::encoded(&Vec::<u8>::new()), Ok(2));
    let unencodable = std::collections::BTreeMap::from([((1, 2), 3)]);
    assert!(matches!(
        transcript::encoded(&unencodable),
        Err(SandboxStoreError::Corrupt(_))
    ));
}

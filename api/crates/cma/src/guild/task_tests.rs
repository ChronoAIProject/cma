//! Guild's account of a work item, read as the task an Agent is given.
use super::*;
use serde_json::json;

fn said() -> Value {
    json!({
        "work_item": {"id": "wki_1", "title": "Tidy the changelog",
            "goal": "Group the entries.", "acceptance_criteria": ["Dates are ISO."],
            "input": "CHANGELOG.md"},
        "comments": [],
        "asks": [
            {"id": "ask_3", "state": "answered", "created_at": "2027-01-15T08:03:00Z",
                "answered_at": "2027-01-15T09:30:00Z",
                "body": {"kind": "review", "run_id": "run_1", "round": 1},
                "answer": {"kind": "review", "verdict": "request_changes",
                    "feedback": "The 2.1 entries are missing."}},
            {"id": "ask_1", "state": "answered", "created_at": "2027-01-15T08:01:00Z",
                "answered_at": "2027-01-15T08:10:00Z",
                "body": {"kind": "question", "text": "Which releases?", "choices": []},
                "answer": {"kind": "question", "text": "All since 2.0."}},
            {"id": "ask_2", "state": "answered", "created_at": "2027-01-15T08:02:00Z",
                "answered_at": "2027-01-15T08:20:00Z",
                "body": {"kind": "routing", "unclaimed": true},
                "answer": {"kind": "routing", "assignee": {"kind": "agent", "id": "agt_1"},
                    "note": "Give it to the docs agent."}},
        ],
        "related": [
            {"work_item_id": "wki_2", "key": "DOC-1", "title": "Collect the entries",
                "status": "completed",
                "result": {"summary": "41 entries found.", "output": {"entries": 41}}},
            {"work_item_id": "wki_3", "key": "DOC-2", "title": "Check the dates",
                "status": "failed",
                "failure": {"code": "turn_failed", "message": "It gave up."}},
            {"work_item_id": "wki_4", "key": "DOC-3", "title": "Find the authors",
                "status": "working"},
        ],
    })
}

fn replied(replied: GuildReplied, asked: Option<&str>, said: &str) -> GuildTaskReply {
    GuildTaskReply {
        replied,
        asked: asked.map(str::to_owned),
        said: said.into(),
    }
}

#[test]
fn what_was_answered_is_read_in_the_order_it_was_answered() {
    let task = read(&said()).unwrap();
    let expected = [
        replied(
            GuildReplied::Answered,
            Some("Which releases?"),
            "All since 2.0.",
        ),
        replied(GuildReplied::Noted, None, "Give it to the docs agent."),
        replied(
            GuildReplied::ChangesAsked,
            None,
            "The 2.1 entries are missing.",
        ),
    ];
    assert!(task.replies == expected);
    // The review that asks for changes is the last thing the Agent reads.
    let text = task.text();
    assert!(text.ends_with("to be changed.\nThe 2.1 entries are missing."));
    // Who was named to take the work is not part of it.
    assert!(!text.contains("agt_1"));
}

#[test]
fn an_ask_that_says_nothing_to_the_agent_is_left_out() {
    let mut said = said();
    said["asks"] = json!([
        // Nobody answered it, or it was taken back.
        {"id": "a", "state": "open", "created_at": "2027-01-15T08:00:00Z",
            "body": {"kind": "question", "text": "Still open?", "choices": []}},
        {"id": "b", "state": "canceled", "created_at": "2027-01-15T08:00:00Z",
            "body": {"kind": "question", "text": "Taken back?", "choices": []},
            "answer": null},
        // A review that took the answer and said no more, and a decision
        // without a note.
        {"id": "c", "answered_at": "2027-01-15T08:01:00Z",
            "body": {"kind": "review", "run_id": "run_1", "round": 1},
            "answer": {"kind": "review", "verdict": "approve", "feedback": " "}},
        {"id": "d", "answered_at": "2027-01-15T08:02:00Z",
            "body": {"kind": "decision", "reason": "attempts_exhausted", "options": []},
            "answer": {"kind": "decision", "choice": "continue"}},
        // A kind of answer, and a verdict, this version does not know.
        {"id": "e", "answered_at": "2027-01-15T08:03:00Z",
            "body": {"kind": "vote"}, "answer": {"kind": "vote", "text": "Unknown kind."}},
        {"id": "f", "answered_at": "2027-01-15T08:04:00Z",
            "body": {"kind": "review", "run_id": "run_1", "round": 2},
            "answer": {"kind": "review", "verdict": "defer", "feedback": "Unknown verdict."}},
        "not an ask",
        // Kept: changes asked for without a word, a review that took the
        // answer with one, and a decision with a note. One with no time
        // of its answer stands where its asking does.
        {"id": "g", "answered_at": "2027-01-15T08:07:00Z",
            "body": {"kind": "review", "run_id": "run_1", "round": 3},
            "answer": {"kind": "review", "verdict": "request_changes"}},
        {"id": "h", "created_at": "2027-01-15T08:05:00Z",
            "body": {"kind": "review", "run_id": "run_1", "round": 4},
            "answer": {"kind": "review", "verdict": "approve", "feedback": "Good."}},
        {"id": "i", "answered_at": "2027-01-15T08:06:00Z",
            "body": {"kind": "decision", "reason": "attempts_exhausted", "options": []},
            "answer": {"kind": "decision", "choice": "continue", "note": "Try once more."}},
    ]);
    let task = read(&said).unwrap();
    let expected = [
        replied(GuildReplied::Accepted, None, "Good."),
        replied(GuildReplied::Noted, None, "Try once more."),
        replied(GuildReplied::ChangesAsked, None, ""),
    ];
    assert!(task.replies == expected);
    let text = task.text();
    for unread in ["Still open", "Taken back", "Unknown"] {
        assert!(!text.contains(unread));
    }

    // No asks at all, or something else in their place.
    for asks in [json!([]), json!(null), json!({"kind": "question"})] {
        said["asks"] = asks;
        assert!(read(&said).unwrap().replies.is_empty());
    }
}

#[test]
fn related_work_is_read_with_its_result_or_why_it_failed() {
    let task = read(&said()).unwrap();
    let work = |label: &str, state: &str, title: &str, outcome: &str| GuildRelatedWork {
        label: label.into(),
        title: title.into(),
        state: state.into(),
        outcome: outcome.into(),
    };
    let expected = [
        work(
            "DOC-1",
            "completed",
            "Collect the entries",
            "41 entries found.\n\nOutput:\n{\"entries\":41}",
        ),
        work(
            "DOC-2",
            "failed",
            "Check the dates",
            "Failed (turn_failed): It gave up.",
        ),
        work("DOC-3", "working", "Find the authors", ""),
    ];
    assert!(task.related == expected);

    // A result without anything put out is its summary alone.
    let mut said = said();
    said["related"] = json!([
        {"key": "DOC-1", "title": "Collect", "status": "completed",
            "result": {"summary": "Found.", "output": null}},
        "not work",
    ]);
    let task = read(&said).unwrap();
    assert!(task.related == [work("DOC-1", "completed", "Collect", "Found.")]);
    said["related"] = json!(null);
    assert!(read(&said).unwrap().related.is_empty());

    // What names no work item is no task.
    said["work_item"] = json!(null);
    assert!(read(&said).is_none());
}

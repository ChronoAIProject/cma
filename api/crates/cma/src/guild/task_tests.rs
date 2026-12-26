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

#[test]
fn messages_about_this_work_are_read_and_those_about_other_work_are_not() {
    let mut said = said();
    said["guidance"] = json!([
        {"id": "gdn_3", "work_item_id": "wki_1", "from": {"type": "member", "id": "mem_1"},
            "text": "Start again with the new list.", "state": "pending",
            "created_at": "2027-01-15T10:00:00.5Z"},
        // Put to this Agent about other work.
        {"id": "gdn_2", "work_item_id": "wki_9", "to": "agt_1",
            "from": {"type": "agent", "id": "agt_2"}, "text": "About other work.",
            "state": "pending", "created_at": "2027-01-15T09:00:00Z"},
        // From a kind of sender this version does not know. Half a
        // second before the first: Guild leaves out a fraction of zero.
        {"id": "gdn_1", "work_item_id": "wki_1", "from": {"type": "council", "id": "cnl_1"},
            "text": "Use the template.", "state": "pending",
            "created_at": "2027-01-15T10:00:00Z"},
        {"id": "gdn_4", "work_item_id": "wki_1", "state": "pending"},
        {"id": "gdn_5", "text": "Names no work."},
        "not a message",
    ]);
    let task = read(&said).unwrap();
    assert!(task.messages == ["Use the template.", "Start again with the new list."]);
    // The last of them is the last thing the Agent reads. Who sent it and
    // what Guild calls it are no part of it.
    let text = task.text();
    assert!(text.ends_with("- Start again with the new list."));
    for unread in ["other work", "Names no", "mem_1", "agt_2", "cnl_1", "gdn_"] {
        assert!(!text.contains(unread));
    }

    // Work that has no id has no messages of its own.
    said["work_item"].as_object_mut().unwrap().remove("id");
    assert!(read(&said).unwrap().messages.is_empty());
    let mut said = self::said();
    for guidance in [json!([]), json!(null), json!({"text": "One alone."})] {
        said["guidance"] = guidance;
        assert!(read(&said).unwrap().messages.is_empty());
    }
}

#[test]
fn what_the_department_asks_is_read_and_nothing_else_of_it() {
    let mut said = said();
    said["department"] = json!({"id": "dpt_1", "name": "Docs",
        "description": "Writes things.", "instructions": "Write in the house style.",
        "leader": {"type": "agent", "id": "agt_7"},
        "extensions": {"example.com/board": {"column": "Hidden"}}});
    let task = read(&said).unwrap();
    assert!(task.department == "Write in the house style.");
    let text = task.text();
    assert!(text.contains("works for it:\nWrite in the house style.\n\nInput:\n"));
    for unread in ["dpt_1", "Docs", "Writes things", "agt_7", "Hidden"] {
        assert!(!text.contains(unread));
    }
    for department in [json!(null), json!("Docs"), json!({"name": "Docs"})] {
        said["department"] = department;
        assert!(read(&said).unwrap().department.is_empty());
    }
}

#[test]
fn earlier_attempts_are_read_in_the_order_they_were_made() {
    let mut said = said();
    said["earlier_runs"] = json!([
        {"id": "run_3", "fence": 3, "state": "submitted",
            "holder": {"type": "agent", "id": "agt_2"},
            "result": {"summary": "Grouped by release.", "output": {"groups": 4}},
            "note": null},
        {"id": "run_1", "fence": 1, "state": "failed",
            "failure": {"code": "turn_failed", "message": "It gave up."}},
        {"id": "run_2", "fence": 2, "state": "handed_off",
            "note": "The dates need a person."},
        // A way of ending this version does not know is given as Guild
        // names it.
        {"id": "run_4", "fence": 4, "state": "abandoned"},
        "not a run",
    ]);
    let task = read(&said).unwrap();
    let attempt = |state: &str, outcome: &str, note: &str| GuildAttempt {
        state: state.into(),
        outcome: outcome.into(),
        note: note.into(),
    };
    let expected = [
        attempt("failed", "Failed (turn_failed): It gave up.", ""),
        attempt("handed_off", "", "The dates need a person."),
        attempt("submitted", "Grouped by release.", ""),
        attempt("abandoned", "", ""),
    ];
    assert!(task.attempts == expected);
    // Which attempt it was, who made it and what it put out besides its
    // words are no part of the task.
    let text = task.text();
    assert!(text.contains("- An earlier attempt (submitted).\nGrouped by release.\n\n"));
    for unread in ["run_3", "agt_2", "groups"] {
        assert!(!text.contains(unread));
    }
    said["earlier_runs"] = json!(null);
    assert!(read(&said).unwrap().attempts.is_empty());
}

#[test]
fn resources_are_read_as_references_with_the_works_own_first() {
    let mut said = said();
    said["inherited_resources"] = json!([
        {"kind": "document", "name": "Style guide", "uri": "https://docs.example/style"},
        {"kind": "url", "name": "No address"},
        "not a resource",
    ]);
    said["work_item"]["resources"] = json!([
        {"kind": "git_repository", "name": "Changelog",
            "uri": "https://git.example/org/changelog", "version": "main"},
        {"kind": "url", "name": "Blank", "uri": "  ", "version": null},
    ]);
    let task = read(&said).unwrap();
    let resource = |kind: &str, name: &str, address: &str, version: &str| GuildResource {
        kind: kind.into(),
        name: name.into(),
        address: address.into(),
        version: version.into(),
        inherited: false,
    };
    let expected = [
        resource(
            "git_repository",
            "Changelog",
            "https://git.example/org/changelog",
            "main",
        ),
        GuildResource {
            inherited: true,
            ..resource("document", "Style guide", "https://docs.example/style", "")
        },
    ];
    assert!(task.resources == expected);
    let text = task.text();
    assert!(text.contains("\n- git_repository: Changelog, at https://git.example/org/changelog"));
    assert!(!text.contains("No address") && !text.contains("Blank"));

    said["inherited_resources"] = json!(null);
    said["work_item"]["resources"] = json!({"kind": "url"});
    assert!(read(&said).unwrap().resources.is_empty());
}

#[test]
fn what_guild_says_of_the_agent_of_its_hold_and_of_work_beside_this_is_not_read() {
    let mut said = said();
    said["run"] = json!({"id": "run_9", "work_item_id": "wki_1", "fence": 12_345_678,
        "state": "active", "holder": {"type": "agent", "id": "agt_1"}});
    said["agent_resources"] = json!([
        {"kind": "memory", "name": "Agent memory", "uri": "https://mem.example/agent"},
    ]);
    said["skills"] = json!([{"name": "workspace-skill", "uri": "https://skills.example/one"}]);
    said["peers"] = json!([{"work_item_id": "wki_8", "key": "DOC-8", "title": "A neighbour"}]);
    said["continuation"] = json!("Saved before.");
    said["work_item"]["extensions"] = json!({"example.com/board": {"column": "Elsewhere"}});
    let with = read(&said).unwrap();
    assert!(with == read(&self::said()).unwrap());
    let text = with.text();
    for unread in [
        "run_9",
        "12345678",
        "mem.example",
        "workspace-skill",
        "skills.example",
        "neighbour",
        "DOC-8",
        "Saved before",
        "Elsewhere",
    ] {
        assert!(!text.contains(unread));
    }
}

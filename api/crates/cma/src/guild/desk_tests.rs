//! Guild's work as this service's Agents take it and give it up, against
//! a server in Guild's place.
use super::*;
use cma_trigger::guild_shares::work::{
    GuildEndAnswer, GuildEnding, GuildKeepAnswer, GuildOpenWork, GuildQuestionReply,
    GuildResumeAnswer, GuildRun, GuildRunHold, GuildRunPhase, GuildTakeAnswer, GuildTakeRefusal,
    GuildTokens, GuildWait, GuildWaitOpening, GuildWorkDesk as _,
};

const ITEM: &str = "wki_01kd2yq6v8w3x5z7a9b1c2d3e9";
const RUN: &str = "run_01kd2yq6v8w3x5z7a9b1c2d3e9";
const ASK_KEY: &str = "cma-ask-1";

fn held() -> GuildRunHold {
    GuildRunHold {
        run_id: RUN.into(),
        fence: 7,
    }
}

/// The record of work asked for, and of the same work once given.
fn run(hold: Option<GuildRunHold>) -> GuildRun {
    GuildRun {
        share_id: GuildShareId(SHARE.into()),
        guild_workspace_id: WORKSPACE.into(),
        agent_ref: GUILD_AGENT.into(),
        work_item_id: ITEM.into(),
        ask_key: ASK_KEY.into(),
        phase: match hold {
            Some(_) => GuildRunPhase::Held,
            None => GuildRunPhase::Claiming,
        },
        hold,
        question: None,
        ending: None,
        now: 1_800_000_000,
        asked_at: 1_800_000_000,
        taken_at: None,
        held_from: 1_800_000_000,
        keep_due: None,
        attempts: 0,
        halted: false,
        can_wait: false,
        claim: 1,
    }
}

fn briefing(state: &str) -> Value {
    json!({
        "run": {"id": RUN, "work_item_id": ITEM, "fence": 7, "state": state,
            "lease_expires_at": "2027-01-15T08:05:00Z"},
        "work_item": {"id": ITEM, "title": "Check the nightly build",
            "goal": "Say whether it **passes**.",
            "acceptance_criteria": ["Each check is named.", "Failures are quoted."],
            "input": {"branch": "main", "attempt": 2},
            "resources": [{"kind": "url", "name": "Build log",
                "uri": "https://ci.example/builds/7"}],
            "extensions": {"example.com/board": {"column": "Not read."}}},
        "department": {"name": "Not read.", "instructions": "Quote, do not retell."},
        "inherited_resources": [],
        "agent_resources": [{"kind": "memory", "name": "Not read.",
            "uri": "https://unvisited.example/memory"}],
        "skills": [{"name": "Not read."}],
        "peers": [{"work_item_id": "wki_9", "key": "OPS-9", "title": "Not read."}],
        "continuation": "Not read.",
        "comments": [
            {"id": "c2", "text": "Second.", "created_at": "2027-01-15T08:02:00Z"},
            {"id": "c1", "text": "First.", "created_at": "2027-01-15T08:01:00Z"},
        ],
        "guidance": [
            {"id": "gdn_1", "work_item_id": ITEM, "text": "Check the release branch too.",
                "state": "pending", "created_at": "2027-01-15T08:04:00Z"},
            // About other work, put to this Agent.
            {"id": "gdn_2", "work_item_id": "wki_9", "text": "Not read.",
                "state": "pending", "created_at": "2027-01-15T08:04:30Z"},
        ],
        "asks": [{"id": "ask_1", "state": "answered", "answered_at": "2027-01-15T08:03:00Z",
            "body": {"kind": "review", "run_id": RUN, "round": 1},
            "answer": {"kind": "review", "verdict": "request_changes",
                "feedback": "Quote the failures."}}],
        "related": [{"work_item_id": ITEM, "key": "OPS-7", "title": "Build it",
            "status": "completed", "result": {"summary": "Built at 02:00."}}],
        "earlier_runs": [{"id": "run_0", "work_item_id": ITEM, "fence": 6, "state": "submitted",
            "result": {"summary": "It passes."}, "note": null}],
    })
}

fn given(state: &str) -> Reply {
    reply(201, Some(JSON), briefing(state))
}

fn over() -> Reply {
    refused(409, "stale_fence", json!({"run_ended": true}))
}

fn waiting(mut reply: Reply, seconds: &str) -> Reply {
    reply.wait = Some(seconds.to_owned());
    reply
}

fn run_address(call: &str) -> String {
    format!("/guild/v1/workspaces/{WORKSPACE}/runs/{RUN}/{call}")
}

#[tokio::test]
async fn work_is_asked_for_as_the_listed_agent_and_read_as_guild_gives_it() {
    let guild = Guild::answering(vec![given("active")]).await;
    let GuildTakeAnswer::Taken { hold, task } = guild.client.take(&run(None)).await else {
        panic!("the work was given");
    };
    assert_eq!(hold, held());
    assert_eq!(task.title, "Check the nightly build");
    assert_eq!(task.goal, "Say whether it **passes**.");
    assert_eq!(
        task.acceptance,
        ["Each check is named.", "Failures are quoted."]
    );
    // What it was given to work on, as Guild wrote it down.
    let input: Value = serde_json::from_str(task.input.as_deref().unwrap()).unwrap();
    assert_eq!(input, json!({"branch": "main", "attempt": 2}));
    // Oldest first, whatever order Guild gives them in.
    assert_eq!(task.comments, ["First.", "Second."]);
    // What the department asks, what the work comes with, what the work
    // before this came to, how an earlier attempt ended and what a review
    // asked to be changed. What was left for whoever does the work
    // stands last.
    let text = task.text();
    assert!(text.contains("works for it:\nQuote, do not retell.\n\nInput:\n"));
    assert!(text.contains("\n- url: Build log, at https://ci.example/builds/7\n"));
    assert!(text.contains("- OPS-7 (completed): Build it\nBuilt at 02:00."));
    assert!(text.contains("- An earlier attempt (submitted).\nIt passes.\n\n"));
    assert!(text.contains("to be changed.\nQuote the failures.\n\nMessages left"));
    assert!(text.ends_with("\n- Check the release branch too."));
    // Nothing else of the answer reaches the Agent, and nothing of how
    // the work is held.
    assert!(!text.contains("Not read") && !text.contains("unvisited.example"));
    assert!(!text.contains(RUN) && !text.contains("run_0"));

    let heard = guild.script.heard.lock().unwrap();
    let call = &heard[0];
    assert_eq!(heard.len(), 1);
    let address = format!("/guild/v1/workspaces/{WORKSPACE}/work-items/{ITEM}/claim");
    assert_eq!(
        (&call.method, call.address.as_str()),
        (&Asked::POST, address.as_str())
    );
    assert_eq!(call.headers["idempotency-key"], ASK_KEY);
    assert_eq!(call.headers["acting-as"], GUILD_AGENT);
    assert_eq!(call.headers["authorization"], "Bearer synthetic-token-1");
    assert!(!call.headers.contains_key("fencing-token"));
    let body: Value = serde_json::from_str(&call.body).unwrap();
    assert_eq!(
        body,
        json!({"lease_seconds": 300, "accepts_guidance": false})
    );
}

#[tokio::test]
async fn work_that_comes_with_values_guild_adds_later_is_taken_all_the_same() {
    let later = json!({"type": "squad", "id": "sqd_1"});
    let mut said = briefing("active");
    said["run"]["holder"] = later.clone();
    said["run"]["cause"] = json!("a_cause_from_later");
    said["work_item"]["status"] = json!("triaged");
    said["work_item"]["priority"] = json!("whenever");
    said["work_item"]["assignee"] = later.clone();
    said["work_item"]["resources"][0]["kind"] = json!("a_kind_from_later");
    said["comments"][0]["author"] = json!({"kind": "automation", "id": "aut_1"});
    said["related"][0]["status"] = json!("triaged");
    said["earlier_runs"][0]["state"] = json!("superseded");
    let vote = json!({"id": "ask_2", "state": "settled", "answered_at": "2027-01-15T08:03:30Z",
        "body": {"kind": "vote", "run_id": RUN},
        "answer": {"kind": "vote", "by": later, "text": "Not read."}});
    said["asks"].as_array_mut().unwrap().push(vote);
    let guild = Guild::answering(vec![reply(201, Some(JSON), said)]).await;
    let GuildTakeAnswer::Taken { hold, task } = guild.client.take(&run(None)).await else {
        panic!("the work was given");
    };
    assert_eq!(hold, held());
    // What Guild names is passed on as it names it. An answer of a kind
    // this version does not know says nothing, and costs the others
    // nothing.
    let text = task.text();
    assert!(text.contains("\n- a_kind_from_later: Build log, at https://ci.example/builds/7\n"));
    assert!(text.contains("- OPS-7 (triaged): Build it\nBuilt at 02:00."));
    assert!(text.contains("- An earlier attempt (superseded).\nIt passes.\n\n"));
    assert!(text.contains("to be changed.\nQuote the failures.\n\nMessages left"));
    assert_eq!(task.comments, ["First.", "Second."]);
    assert_eq!(task.replies.len(), 1);
    assert!(!text.contains("Not read"));

    // Work given in a state this version does not know is not work to
    // start: it is taken for work that is over, and left to Guild.
    let guild = Guild::answering(vec![given("a_state_from_later")]).await;
    let refused = GuildTakeAnswer::Refused(GuildTakeRefusal::Over);
    assert_eq!(guild.client.take(&run(None)).await, refused);
}

#[tokio::test]
async fn each_refusal_to_give_work_is_told_apart() {
    for (said, expected) in [
        (
            refused(409, "not_claimable", json!({})),
            GuildTakeRefusal::NotOffered,
        ),
        // Given under this key before, and over since.
        (over(), GuildTakeRefusal::Over),
        (given("revoked"), GuildTakeRefusal::Over),
        (given("submitted"), GuildTakeRefusal::Over),
        (
            refused(409, "invalid_state", json!({"current": "stopped"})),
            GuildTakeRefusal::WorkspaceStopped,
        ),
        (
            refused(409, "invalid_state", json!({"conflict": {"stopped": true}})),
            GuildTakeRefusal::WorkspaceStopped,
        ),
        (
            refused(409, "limit_reached", json!({"limit": "runs_per_period"})),
            GuildTakeRefusal::Limit,
        ),
        (
            refused(403, "forbidden", json!({})),
            GuildTakeRefusal::NotConnected,
        ),
        (
            refused(404, "not_found", json!({})),
            GuildTakeRefusal::NotConnected,
        ),
        (
            refused(400, "invalid_request", json!({})),
            GuildTakeRefusal::Other,
        ),
        (
            refused(409, "invalid_state", json!({"current": "erasing"})),
            GuildTakeRefusal::Other,
        ),
        (
            refused(409, "idempotency_conflict", json!({})),
            GuildTakeRefusal::Other,
        ),
    ] {
        let guild = Guild::answering(vec![said]).await;
        let answer = guild.client.take(&run(None)).await;
        assert_eq!(answer, GuildTakeAnswer::Refused(expected));
        assert_eq!(guild.calls(), 1);
    }
}

#[tokio::test]
async fn an_asking_that_settled_nothing_is_to_be_made_again() {
    let unreadable = |change: fn(&mut Value)| {
        let mut said = briefing("active");
        change(&mut said);
        reply(201, Some(JSON), said)
    };
    let seventeen = Some(Duration::from_secs(17));
    for (said, asked) in [
        (
            waiting(refused(429, "rate_limited", json!({})), "17"),
            seventeen,
        ),
        (
            waiting(refused(503, "unavailable", json!({"reason": "busy"})), "17"),
            seventeen,
        ),
        (
            waiting(refused(503, "identity_unavailable", json!({})), "17"),
            seventeen,
        ),
        // The first asking under this key is still being answered.
        (
            waiting(refused(409, "idempotency_in_flight", json!({})), "17"),
            seventeen,
        ),
        (refused(500, "internal", json!({})), None),
        // Not an answer that can be taken as giving the work.
        (reply(200, Some(JSON), briefing("active")), None),
        (reply(201, Some(JSON), "{"), None),
        (unreadable(|said| said["run"]["fence"] = json!(0)), None),
        (unreadable(|said| said["run"]["fence"] = json!("7")), None),
        (
            unreadable(|said| said["run"]["id"] = json!("two words")),
            None,
        ),
        (unreadable(|said| said["work_item"] = Value::Null), None),
        (
            reply(404, Some("text/html"), "<html>not found</html>"),
            None,
        ),
    ] {
        let guild = Guild::answering(vec![said]).await;
        assert_eq!(
            guild.client.take(&run(None)).await,
            GuildTakeAnswer::Later(asked)
        );
        assert_eq!(guild.calls(), 1);
    }
}

#[tokio::test]
async fn a_long_account_of_the_work_is_read_and_an_endless_one_is_not() {
    let mut said = briefing("active");
    said["work_item"]["goal"] = json!("g".repeat(600 * 1024));
    let guild = Guild::answering(vec![reply(201, Some(JSON), said.clone())]).await;
    let answer = guild.client.take(&run(None)).await;
    assert!(matches!(answer, GuildTakeAnswer::Taken { .. }));

    said["work_item"]["goal"] = json!("g".repeat(5 * 1024 * 1024));
    let guild = Guild::answering(vec![reply(201, Some(JSON), said)]).await;
    assert_eq!(
        guild.client.take(&run(None)).await,
        GuildTakeAnswer::Later(None)
    );
}

#[tokio::test]
async fn guild_is_told_that_work_is_held_under_the_number_it_gave() {
    let kept = json!({"run_id": RUN, "fence": 7, "state": "active", "lease_seconds": 300});
    let guild = Guild::answering(vec![reply(202, Some(JSON), kept)]).await;
    let held = run(Some(held()));
    assert_eq!(
        guild.client.keep(&held, "working").await,
        GuildKeepAnswer::Kept
    );

    let heard = guild.script.heard.lock().unwrap();
    let call = &heard[0];
    let address = run_address("heartbeat");
    assert_eq!(
        (&call.method, call.address.as_str()),
        (&Asked::POST, address.as_str())
    );
    assert_eq!(call.headers["fencing-token"], "7");
    assert_eq!(call.headers["acting-as"], GUILD_AGENT);
    assert!(!call.headers.contains_key("prefer"));
    assert!(!call.headers.contains_key("idempotency-key"));
    let body: Value = serde_json::from_str(&call.body).unwrap();
    assert_eq!(body, json!({"lease_seconds": 300, "progress": "working"}));
}

#[tokio::test]
async fn work_guild_no_longer_counts_as_held_is_over_and_anything_else_is_not() {
    let state = |state: &str| reply(200, Some(JSON), json!({"id": RUN, "state": state}));
    for (said, expected) in [
        (state("active"), GuildKeepAnswer::Kept),
        (state("revoked"), GuildKeepAnswer::Over),
        (state("expired"), GuildKeepAnswer::Over),
        (state("a_state_from_later"), GuildKeepAnswer::Over),
        (over(), GuildKeepAnswer::Over),
        // Over whatever the refusal is called, when Guild says so.
        (
            refused(409, "a_code_from_later", json!({"run_ended": true})),
            GuildKeepAnswer::Over,
        ),
        (refused(403, "forbidden", json!({})), GuildKeepAnswer::Over),
        (refused(404, "not_found", json!({})), GuildKeepAnswer::Over),
        // Guild did not say that the work is over, so it is not taken to be.
        (
            refused(409, "a_code_from_later", json!({})),
            GuildKeepAnswer::Later(None),
        ),
        (
            refused(409, "limit_reached", json!({"run_ended": false})),
            GuildKeepAnswer::Later(None),
        ),
        (
            refused(400, "invalid_request", json!({})),
            GuildKeepAnswer::Later(None),
        ),
        (
            refused(500, "internal", json!({})),
            GuildKeepAnswer::Later(None),
        ),
        (
            waiting(refused(503, "unavailable", json!({})), "17"),
            GuildKeepAnswer::Later(Some(Duration::from_secs(17))),
        ),
        (
            reply(200, Some(JSON), json!({"id": RUN})),
            GuildKeepAnswer::Later(None),
        ),
        (reply(204, None, ""), GuildKeepAnswer::Later(None)),
        (
            reply(404, Some("text/html"), "<html>not found</html>"),
            GuildKeepAnswer::Later(None),
        ),
    ] {
        let guild = Guild::answering(vec![said]).await;
        let answer = guild.client.keep(&run(Some(held())), "queued").await;
        assert_eq!(answer, expected);
        assert_eq!(guild.calls(), 1);
    }
    // Work that was never given has nothing to be told of.
    let guild = Guild::answering(vec![]).await;
    assert_eq!(
        guild.client.keep(&run(None), "queued").await,
        GuildKeepAnswer::Over
    );
}

#[tokio::test]
async fn each_ending_is_told_as_guild_writes_it() {
    let used = Some(GuildTokens {
        input: 1200,
        output: 340,
    });
    let usage = json!({"input_tokens": 1200, "output_tokens": 340, "spend_micros": 0});
    let done = GuildEnding::Done {
        answer: "All three checks pass.".into(),
    };
    let given_back = GuildEnding::GivenBack {
        why: "The Agent did not get to start this work.",
        counts: false,
    };
    let failed = GuildEnding::Failed {
        code: "runtime_lost".into(),
        what: "The Agent's turn failed.",
        again: true,
    };
    let waiting = GuildEnding::Waiting {
        why: "The Agent asked its owner to approve a step.",
    };
    for (ending, call, expected) in [
        (
            done,
            "submit",
            json!({"result": {"summary": "All three checks pass."}, "usage": usage}),
        ),
        (
            given_back,
            "release",
            json!({"reason": "The Agent did not get to start this work.", "counts": false,
                "usage": usage}),
        ),
        (
            failed,
            "fail",
            json!({"failure": {"code": "runtime_lost", "message": "The Agent's turn failed."},
                "retryable": true, "usage": usage}),
        ),
        (
            waiting,
            "pause",
            json!({"until": {"type": "authorization",
                "reason": "The Agent asked its owner to approve a step."}, "usage": usage}),
        ),
        (
            GuildEnding::WaitingForWork,
            "pause",
            json!({"until": {"type": "children"}, "usage": usage}),
        ),
    ] {
        let guild = Guild::answering(vec![reply(200, Some(JSON), json!({"id": ITEM}))]).await;
        let held = run(Some(held()));
        let answer = guild.client.end(&held, "cma-end-1", &ending, used).await;
        assert_eq!(answer, GuildEndAnswer::Accepted);
        let heard = guild.script.heard.lock().unwrap();
        let said = &heard[0];
        let address = run_address(call);
        assert_eq!(
            (&said.method, said.address.as_str()),
            (&Asked::POST, address.as_str())
        );
        assert_eq!(said.headers["idempotency-key"], "cma-end-1");
        assert_eq!(said.headers["fencing-token"], "7");
        assert_eq!(said.headers["acting-as"], GUILD_AGENT);
        let body: Value = serde_json::from_str(&said.body).unwrap();
        assert_eq!(body, expected, "{call}");
    }

    // What the turn used is left out when it is not known.
    let guild = Guild::answering(vec![reply(200, Some(JSON), json!({"id": ITEM}))]).await;
    let done = GuildEnding::Done {
        answer: "Done.".into(),
    };
    guild
        .client
        .end(&run(Some(held())), "cma-end-1", &done, None)
        .await;
    let heard = guild.script.heard.lock().unwrap();
    let body: Value = serde_json::from_str(&heard[0].body).unwrap();
    assert_eq!(body, json!({"result": {"summary": "Done."}}));
}

#[tokio::test]
async fn what_guild_makes_of_an_ending_is_told_apart() {
    let done = GuildEnding::Done {
        answer: "Done.".into(),
    };
    let seventeen = Some(Duration::from_secs(17));
    for (said, expected) in [
        (
            reply(200, Some(JSON), json!({"id": ITEM})),
            GuildEndAnswer::Accepted,
        ),
        (over(), GuildEndAnswer::Over),
        (
            refused(409, "a_code_from_later", json!({"run_ended": true})),
            GuildEndAnswer::Over,
        ),
        (refused(403, "forbidden", json!({})), GuildEndAnswer::Over),
        (refused(404, "not_found", json!({})), GuildEndAnswer::Over),
        // The key was used to say something else. Said again under it,
        // the ending would never be taken.
        (
            refused(409, "idempotency_conflict", json!({})),
            GuildEndAnswer::KeyUsed,
        ),
        (
            waiting(refused(409, "idempotency_in_flight", json!({})), "17"),
            GuildEndAnswer::Later(seventeen),
        ),
        (
            waiting(refused(429, "rate_limited", json!({})), "17"),
            GuildEndAnswer::Later(seventeen),
        ),
        (
            waiting(refused(503, "unavailable", json!({})), "17"),
            GuildEndAnswer::Later(seventeen),
        ),
        (
            refused(500, "internal", json!({})),
            GuildEndAnswer::Later(None),
        ),
        (
            reply(502, Some("text/html"), "<html>bad gateway</html>"),
            GuildEndAnswer::Later(None),
        ),
        // Work that came of this work is still open.
        (
            refused(409, "open_children", json!({})),
            GuildEndAnswer::Unfinished,
        ),
        // Saying it again would change nothing.
        (
            refused(400, "invalid_request", json!({})),
            GuildEndAnswer::Refused,
        ),
        (
            refused(413, "payload_too_large", json!({})),
            GuildEndAnswer::Refused,
        ),
        (
            refused(409, "invalid_state", json!({"current": "paused"})),
            GuildEndAnswer::Refused,
        ),
    ] {
        let guild = Guild::answering(vec![said]).await;
        let answer = guild
            .client
            .end(&run(Some(held())), "cma-end-1", &done, None)
            .await;
        assert_eq!(answer, expected);
        assert_eq!(guild.calls(), 1);
    }
}

#[tokio::test]
async fn every_guild_request_names_the_actor_for_its_operation() {
    let workspace = format!("/guild/v1/workspaces/{WORKSPACE}");
    let expected = [
        (Asked::PUT, agent_address(), None),
        (Asked::DELETE, agent_address(), None),
        (
            Asked::GET,
            format!("/guild/v1/runtimes/{RUNTIME}/connections?limit=1"),
            None,
        ),
        (Asked::GET, workspace.clone(), Some(RUNTIME)),
        (
            Asked::GET,
            format!("{workspace}/work-items?claimable=true&limit=200"),
            Some(RUNTIME),
        ),
        (
            Asked::POST,
            format!("{workspace}/work-items/{ITEM}/claim"),
            Some(GUILD_AGENT),
        ),
        (Asked::POST, run_address("heartbeat"), Some(GUILD_AGENT)),
        (Asked::POST, run_address("submit"), Some(GUILD_AGENT)),
        (Asked::POST, run_address("release"), Some(GUILD_AGENT)),
        (Asked::POST, run_address("fail"), Some(GUILD_AGENT)),
        (Asked::POST, run_address("pause"), Some(GUILD_AGENT)),
        (Asked::POST, run_address("pause"), Some(GUILD_AGENT)),
    ];
    // Only the outgoing requests matter here. A refusal gives each call a single reply.
    let guild = Guild::answering(vec![refused(404, "not_found", json!({})); expected.len()]).await;
    let client = &guild.client;
    guild.list().await;
    guild.withdraw().await;
    client.recognition().await;
    client.stopped(WORKSPACE).await;
    client.open_work(WORKSPACE, None).await;
    client.take(&run(None)).await;
    let held = run(Some(held()));
    client.keep(&held, "working").await;
    for ending in [
        GuildEnding::Done {
            answer: "Done".into(),
        },
        GuildEnding::GivenBack {
            why: "Not started",
            counts: false,
        },
        GuildEnding::Failed {
            code: "runtime_lost".into(),
            what: "Turn failed",
            again: true,
        },
        GuildEnding::Waiting {
            why: "Needs approval",
        },
        GuildEnding::WaitingForWork,
    ] {
        client.end(&held, "cma-end-1", &ending, None).await;
    }

    let heard = guild.script.heard.lock().unwrap();
    assert_eq!(heard.len(), expected.len());
    for (call, (method, address, actor)) in heard.iter().zip(expected) {
        assert_eq!(call.method, method, "{address}");
        assert_eq!(call.address, address);
        let acting_as: Vec<_> = call
            .headers
            .get_all("acting-as")
            .iter()
            .map(|id| id.to_str().unwrap())
            .collect();
        assert_eq!(acting_as, actor.as_slice(), "{address}");
    }
}

#[tokio::test]
async fn whether_a_workspace_is_stopped_is_read_from_guild_alone() {
    let stopped = json!({"at": "2027-01-15T08:00:00Z", "reason": "review"});
    for (said, expected) in [
        (
            reply(
                200,
                Some(JSON),
                json!({"id": WORKSPACE, "state": "active", "stopped": null}),
            ),
            Some(false),
        ),
        (
            reply(200, Some(JSON), json!({"id": WORKSPACE, "state": "active"})),
            Some(false),
        ),
        (
            reply(
                200,
                Some(JSON),
                json!({"id": WORKSPACE, "state": "active", "stopped": stopped}),
            ),
            Some(true),
        ),
        (reply(200, Some(JSON), json!({"stopped": null})), None),
        (reply(200, Some(JSON), "[]"), None),
        (refused(404, "not_found", json!({})), None),
        (refused(503, "unavailable", json!({})), None),
        (reply(200, Some("text/html"), "<html></html>"), None),
    ] {
        let guild = Guild::answering(vec![said]).await;
        let result = guild.client.stopped(WORKSPACE).await;
        let heard = guild.script.heard.lock().unwrap();
        let address = format!("/guild/v1/workspaces/{WORKSPACE}");
        assert_eq!(
            (&heard[0].method, heard[0].address.as_str()),
            (&Asked::GET, address.as_str())
        );
        assert_eq!(
            heard[0]
                .headers
                .get("acting-as")
                .and_then(|id| id.to_str().ok()),
            Some(RUNTIME)
        );
        assert_eq!(result, expected);
    }
}

#[tokio::test]
async fn open_work_is_asked_for_once_for_every_agent_of_this_service() {
    let page = json!({
        "items": [
            {"id": "wki_1", "claimable_by": [GUILD_AGENT, "agt_other", "two words", 7]},
            {"id": "wki_2"},
            {"id": "two words", "claimable_by": [GUILD_AGENT]},
            {"title": "nameless"},
        ],
        "next_cursor": "cur_2",
        "as_of": 41,
    });
    let last = json!({"items": [], "next_cursor": null});
    let guild = Guild::answering(vec![
        reply(200, Some(JSON), page),
        reply(200, Some(JSON), last),
    ])
    .await;
    let first = guild.client.open_work(WORKSPACE, None).await.unwrap();
    let expected = GuildOpenWork {
        items: vec![
            ("wki_1".into(), vec![GUILD_AGENT.into(), "agt_other".into()]),
            ("wki_2".into(), vec![]),
        ],
        next: Some("cur_2".into()),
    };
    assert_eq!(first, expected);
    let rest = guild
        .client
        .open_work(WORKSPACE, first.next.as_deref())
        .await;
    assert_eq!(rest, Some(GuildOpenWork::default()));

    {
        let heard = guild.script.heard.lock().unwrap();
        let address = format!("/guild/v1/workspaces/{WORKSPACE}/work-items");
        assert_eq!(
            heard[0].address,
            format!("{address}?claimable=true&limit=200")
        );
        assert_eq!(
            heard[1].address,
            format!("{address}?claimable=true&limit=200&cursor=cur_2")
        );
        // Asked as the service itself, which is how Guild answers for all of
        // its Agents at once.
        assert_eq!(heard[0].headers["acting-as"], RUNTIME);
        assert_eq!(heard[0].method, Asked::GET);
    }

    // A Guild that does not know this way of asking refuses, and nothing
    // is asked in its place.
    for said in [
        refused(400, "invalid_request", json!({})),
        refused(503, "unavailable", json!({})),
        reply(200, Some(JSON), json!({"items": "none"})),
    ] {
        let guild = Guild::answering(vec![said]).await;
        assert_eq!(guild.client.open_work(WORKSPACE, None).await, None);
        assert_eq!(guild.calls(), 1);
    }
}

#[tokio::test]
async fn guild_question_uses_the_originator_and_distinct_run_fences() {
    let mut task = briefing("active");
    task["work_item"]["originator"] = json!("mem_origin");
    let created = json!({"id":"ask_one","work_item_id":ITEM});
    let guild = Guild::answering(vec![
        reply(201, Some(JSON), task),
        reply(201, Some(JSON), created.clone()),
        reply(201, Some(JSON), created),
        reply(200, Some(JSON), json!({})),
    ])
    .await;
    let run = run(Some(held()));
    let request = guild
        .client
        .prepare_question(&run, "Which build?")
        .await
        .unwrap();
    for _ in 0..2 {
        assert_eq!(
            guild.client.post_question(&run, &request).await,
            GuildQuestionReply::Posted("ask_one".into())
        );
    }
    let wait = GuildEnding::WaitingForAnswer {
        ask_id: "ask_one".into(),
    };
    let used = GuildTokens {
        input: 7,
        output: 9,
    };
    assert_eq!(
        guild.client.end(&run, "pause-one", &wait, Some(used)).await,
        GuildEndAnswer::Accepted
    );
    let calls = guild.script.heard.lock().unwrap();
    assert_eq!(calls.len(), 4);
    let ask = &calls[1];
    assert_eq!(ask.method, Asked::POST);
    assert_eq!(
        ask.address,
        format!("/guild/v1/workspaces/{WORKSPACE}/work-items/{ITEM}/asks")
    );
    assert_eq!(ask.headers["acting-as"], GUILD_AGENT);
    assert_eq!(ask.headers["acting-run"], RUN);
    assert!(!ask.headers.contains_key("fencing-token"));
    assert_eq!(ask.body, calls[2].body);
    assert_ne!(ask.headers["idempotency-key"], ASK_KEY);
    assert_eq!(
        ask.headers["idempotency-key"],
        calls[2].headers["idempotency-key"]
    );
    assert_eq!(
        serde_json::from_str::<Value>(&ask.body).unwrap(),
        json!({"to":{"type":"member","id":"mem_origin"},"text":"Which build?"})
    );
    let pause = &calls[3];
    assert_eq!(pause.address, run_address("pause"));
    assert_eq!(pause.headers["acting-as"], GUILD_AGENT);
    assert_eq!(pause.headers["fencing-token"], "7");
    assert!(!pause.headers.contains_key("acting-run"));
    assert_eq!(pause.headers["idempotency-key"], "pause-one");
    assert_eq!(
        serde_json::from_str::<Value>(&pause.body).unwrap(),
        json!({"until":{"type":"asks","ask_ids":["ask_one"]},
        "usage":{"input_tokens":7,"output_tokens":9,"spend_micros":0}})
    );
}

#[tokio::test]
async fn guild_question_rejects_another_ticket_or_fence_and_classifies_refusals() {
    let mut wrong = briefing("active");
    wrong["work_item"]["originator"] = json!("mem_other");
    let mut changed = wrong.clone();
    wrong["work_item"]["id"] = json!("wki_elsewhere");
    changed["run"]["fence"] = json!(8);
    let guild = Guild::answering(vec![
        reply(201, Some(JSON), wrong),
        reply(201, Some(JSON), changed),
        given("active"),
        over(),
        refused(409, "limit_reached", json!({})),
        over(),
        waiting(refused(429, "rate_limited", json!({})), "11"),
        refused(409, "invalid_state", json!({})),
    ])
    .await;
    let run = run(Some(held()));
    for refusal in [
        GuildTakeRefusal::Other,
        GuildTakeRefusal::Over,
        GuildTakeRefusal::Other,
        GuildTakeRefusal::Over,
    ] {
        assert_eq!(
            guild.client.prepare_question(&run, "What?").await,
            Err(refusal)
        );
    }
    for expected in [
        GuildQuestionReply::Limit,
        GuildQuestionReply::Over,
        GuildQuestionReply::Later(Some(std::time::Duration::from_secs(11))),
        GuildQuestionReply::Refused,
    ] {
        assert_eq!(guild.client.post_question(&run, "{}").await, expected);
    }
}

#[tokio::test]
async fn guild_question_briefing_keeps_the_pair_and_recognizes_our_open_ask() {
    let mut said = briefing("active");
    said["asks"] = json!([
        {"id":"ask_answered","work_item_id":ITEM,"body":{"kind":"question","text":"Which build?"},
         "state":"answered","answer":{"kind":"question","text":"Build nine."}},
        {"id":"ask_other","state":"open","work_item_id":ITEM,"from":{"type":"agent","id":"agt_else"},
         "body":{"kind":"question","text":"Other?"}},
        {"id":"ask_ours","state":"open","work_item_id":ITEM,"from":{"type":"agent","id":GUILD_AGENT},
         "body":{"kind":"question","text":"Ours?"}}]);
    let guild = Guild::answering(vec![reply(201, Some(JSON), said)]).await;
    let GuildTakeAnswer::Taken { task, .. } = guild.client.take(&run(None)).await else {
        panic!()
    };
    assert_eq!(task.open_question.as_deref(), Some("ask_ours"));
    assert!(task
        .text()
        .contains("Question: Which build?\nAnswer: Build nine."));
    assert!(!task.text().contains("Ours?"));
}

#[tokio::test]
async fn a_pause_for_access_leaves_its_requests_for_the_agents_next_attempt() {
    let guild = Guild::answering(vec![reply(200, Some(JSON), json!({}))]).await;
    let requests = vec!["aar_one".to_owned(), "aar_two".to_owned()];
    let why = "The Agent asked its owner for access.";
    let wait = GuildEnding::WaitingForAccess {
        why,
        requests: requests.clone(),
    };
    let run = run(Some(held()));
    let answer = guild.client.end(&run, "pause-one", &wait, None).await;
    assert_eq!(answer, GuildEndAnswer::Accepted);
    let body = {
        let calls = guild.script.heard.lock().unwrap();
        assert_eq!(calls[0].address, run_address("pause"));
        serde_json::from_str::<Value>(&calls[0].body).unwrap()
    };
    assert_eq!(
        body["until"],
        json!({"type": "authorization", "reason": why})
    );

    // Guild gives back what it was told to keep, and nothing of it is
    // part of the task. What does not read as such is nothing.
    let mut again = briefing("active");
    again["continuation"] = body["continuation"].clone();
    let mut many = briefing("active");
    let ids: Vec<String> = (0..40).map(|at| format!("aar_{at}")).collect();
    many["continuation"] = json!(json!({"access_requests": ids}).to_string());
    let mut odd = briefing("active");
    odd["continuation"] = json!(r#"{"access_requests":[1,"","aar_one"]}"#);
    for (said, expected) in [(again, 2), (many, 16), (odd, 1), (briefing("active"), 0)] {
        let guild = Guild::answering(vec![reply(201, Some(JSON), said)]).await;
        let GuildTakeAnswer::Taken { task, .. } = guild.client.take(&self::run(None)).await else {
            panic!("the work was given");
        };
        assert_eq!(task.waited_for.len(), expected);
        assert!(!task.text().contains("aar_"));
    }
}

fn wait() -> GuildWait {
    GuildWait {
        work: GuildWaitOpening {
            share_id: GuildShareId(SHARE.into()),
            guild_workspace_id: WORKSPACE.into(),
            agent_ref: GUILD_AGENT.into(),
            work_item_id: ITEM.into(),
            run_id: RUN.into(),
            requests: vec!["aar_one".into()],
        },
        now: 1_800_000_000,
        until: 1_800_000_000,
        refusals: 0,
        claim: 1,
    }
}

#[tokio::test]
async fn work_that_waited_for_access_goes_on_as_the_agent_whose_attempt_it_was() {
    let mut wait = wait();
    let conflict = |fields: Value| refused(409, "invalid_state", json!({"conflict": fields}));
    let answers = [
        (
            waiting(refused(429, "rate_limited", json!({})), "11"),
            GuildResumeAnswer::Later(Some(std::time::Duration::from_secs(11))),
        ),
        // As the contract has it, and as Guild said it before.
        (
            conflict(json!({"stopped": true})),
            GuildResumeAnswer::Stopped,
        ),
        (
            conflict(json!({"stopped": true, "status": "waiting"})),
            GuildResumeAnswer::Stopped,
        ),
        (
            refused(409, "invalid_state", json!({"current": "stopped"})),
            GuildResumeAnswer::Stopped,
        ),
        // The work does not wait for this any more.
        (
            refused(409, "stale_fence", json!({"run_ended": true})),
            GuildResumeAnswer::Over,
        ),
        (
            conflict(json!({"status": "waiting"})),
            GuildResumeAnswer::Over,
        ),
        (
            refused(409, "invalid_state", json!({"current": "waiting"})),
            GuildResumeAnswer::Over,
        ),
        // Whatever else stands in the way says nothing of that, and
        // neither does that the attempt is over: it is, since it waits.
        (
            conflict(json!({"status": "archived"})),
            GuildResumeAnswer::Refused,
        ),
        (
            conflict(json!({"stopped": false})),
            GuildResumeAnswer::Refused,
        ),
        (
            refused(409, "invalid_state", json!({})),
            GuildResumeAnswer::Refused,
        ),
        (
            refused(409, "idempotency_conflict", json!({})),
            GuildResumeAnswer::Refused,
        ),
        (
            refused(409, "a_code_from_later", json!({"run_ended": true})),
            GuildResumeAnswer::Refused,
        ),
        (
            refused(400, "invalid_request", json!({})),
            GuildResumeAnswer::Refused,
        ),
    ];
    let (mut replies, expected): (Vec<_>, Vec<_>) = answers.into_iter().unzip();
    replies.push(reply(200, Some(JSON), json!({"id": ITEM})));
    let guild = Guild::answering(replies).await;
    for expected in &expected {
        let answer = guild.client.resume(&wait, "answered", "Answered.").await;
        assert_eq!(answer, *expected);
    }
    wait.refusals = 1;
    let answer = guild.client.resume(&wait, "answered", "Answered.").await;
    assert_eq!(answer, GuildResumeAnswer::Resumed);
    let calls = guild.script.heard.lock().unwrap();
    let resume = format!("/guild/v1/workspaces/{WORKSPACE}/work-items/{ITEM}/resume");
    for call in calls.iter() {
        assert_eq!((&call.method, &call.address), (&Asked::POST, &resume));
        assert_eq!(call.headers["acting-as"], GUILD_AGENT);
        assert_eq!(
            serde_json::from_str::<Value>(&call.body).unwrap(),
            json!({"run_id": RUN, "note": "Answered."})
        );
    }
    let key = |at: usize| calls[at].headers["idempotency-key"].clone();
    assert_eq!(key(0), key(1));
    assert_ne!(key(1), key(expected.len()));
}

#[tokio::test]
async fn work_of_an_agent_guild_does_not_hear_waits_until_guild_says_the_agent_is_out() {
    let agent = |state: &str| reply(200, Some(JSON), json!({"id": GUILD_AGENT, "state": state}));
    let missing = || refused(404, "not_found", json!({}));
    let known = || reply(200, Some(JSON), json!({"items": []}));
    let down = || refused(503, "unavailable", json!({}));
    let (over, refused_for_now) = (GuildResumeAnswer::Over, GuildResumeAnswer::Refused);
    for (said, expected) in [
        (vec![agent("archived")], over),
        // Not connected takes every Agent of this service out, and is
        // believed of a Guild that knows this service.
        (vec![missing(), known()], over),
        (vec![missing(), missing()], refused_for_now),
        (vec![missing(), down()], refused_for_now),
        (vec![agent("active")], refused_for_now),
        (vec![agent("paused")], refused_for_now),
        (vec![agent("a_state_from_later")], refused_for_now),
        (vec![down()], refused_for_now),
        (vec![refused(403, "forbidden", json!({}))], refused_for_now),
    ] {
        for turned_away in [refused(403, "forbidden", json!({})), missing()] {
            let calls = 1 + said.len();
            let mut replies = vec![turned_away];
            replies.extend(said.iter().cloned());
            let guild = Guild::answering(replies).await;
            let answer = guild.client.resume(&wait(), "ended", "Ended.").await;
            assert_eq!(answer, expected);
            assert_eq!(guild.calls(), calls);
        }
    }
}

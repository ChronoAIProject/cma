use super::*;
use serde_json::json;

const RUNTIME: &str = "rtm_01kd2yq6v8w3x5z7a9b1c2d3e9";
const OTHER_RUNTIME: &str = "rtm_01kd2yq6v8w3x5z7a9b1c2d3f0";
const WORKSPACE: &str = "wsp_01kd2yq6v8w3x5z7a9b1c2d3e4";
const WORK: &str = "wrk_01kd2yq6v8w3x5z7a9b1c2d3e6";
const AGENT: &str = "agt_01kd2yq6v8w3x5z7a9b1c2d3e8";
const RUN: &str = "run_01kd2yq6v8w3x5z7a9b1c2d3f1";

/// An event as Guild sends one, with everything its envelope has.
fn event(id: &str, kind: &str, data: Value) -> Value {
    json!({
        "specversion": "1.0",
        "id": id,
        "source": format!("/v1/workspaces/{WORKSPACE}"),
        "type": kind,
        "subject": WORK,
        "time": "2026-12-22T10:00:00.123Z",
        "datacontenttype": "application/json",
        "dataschema": format!("https://spec.example/coordination/v1/events/{kind}.json"),
        "workspaceid": WORKSPACE,
        "sequence": "0000000000000000042",
        "actortype": "member",
        "actorid": "mem_01kd2yq6v8w3x5z7a9b1c2d3e7",
        "data": data,
    })
}

fn work_item() -> Value {
    json!({"id": WORK, "key": "OPS-42", "revision": 3, "status": "queued", "root_id": WORK,
        "assignee": {"type": "agent", "id": AGENT},
        "originator": "mem_01kd2yq6v8w3x5z7a9b1c2d3e7", "priority": "normal"})
}

fn offered() -> Value {
    json!({"work_item": work_item(), "candidates": [{"type": "agent", "id": AGENT}], "offer": 1})
}

fn moved(runtime: Value, state: &str) -> Value {
    json!({"work_item": work_item(), "from": "in_progress", "cause": "lease_expired",
        "run": {"id": RUN, "fence": 7, "holder": {"type": "agent", "id": AGENT},
            "runtime_id": runtime, "state": state,
            "usage": {"input_tokens": 10, "output_tokens": 2}},
        "failure_code": null})
}

fn batch(elements: &[Value]) -> Batch {
    decode(
        Value::from(elements.to_vec()).to_string().as_bytes(),
        RUNTIME,
    )
    .unwrap()
}

fn kept(id: &str, change: GuildWorkChange) -> GuildWorkEvent {
    GuildWorkEvent {
        event_id: id.into(),
        guild_workspace_id: WORKSPACE.into(),
        sequence: Some(42),
        change,
    }
}

#[test]
fn the_five_changes_this_service_acts_on_are_kept_with_their_ids_and_states() {
    let agent = json!({"id": AGENT, "revision": 4, "fields": ["state"], "runtime_id": RUNTIME,
        "external_id": "gsh_11111111111111111111111111111111", "state": "paused"});
    let connection = json!({"runtime_id": RUNTIME, "revision": 2,
        "scopes": ["agents_manage", "work_perform"], "connected": false,
        "delivery_state": "healthy"});
    let stopped = json!({"id": WORKSPACE, "revision": 9, "fields": ["stopped"],
        "state": "active", "stopped": true});
    let resumed = json!({"id": WORKSPACE, "revision": 10, "fields": ["stopped"],
        "state": "active"});
    let read = batch(&[
        event("evt_1", "work_item.offered", offered()),
        event("evt_2", "work_item.moved", moved(json!(RUNTIME), "expired")),
        event("evt_3", "agent.updated", agent),
        event("evt_4", "connection.updated", connection),
        event("evt_5", "workspace.updated", stopped),
        event("evt_6", "workspace.updated", resumed),
    ]);
    let expected = vec![
        kept(
            "evt_1",
            GuildWorkChange::WorkOffered {
                work_item_id: WORK.into(),
                candidates: vec![AGENT.into()],
            },
        ),
        kept(
            "evt_2",
            GuildWorkChange::RunEnded {
                work_item_id: WORK.into(),
                run_id: RUN.into(),
                state: "expired".into(),
            },
        ),
        kept(
            "evt_3",
            GuildWorkChange::AgentChanged {
                agent_id: AGENT.into(),
            },
        ),
        kept("evt_4", GuildWorkChange::ConnectionChanged),
        kept(
            "evt_5",
            GuildWorkChange::WorkspaceStopChanged { stopped: true },
        ),
        kept(
            "evt_6",
            GuildWorkChange::WorkspaceStopChanged { stopped: false },
        ),
    ];
    assert_eq!((read.ignored, read.unreadable), (0, 0));
    assert_eq!(read.events, expected);
    assert!(read.events.iter().all(GuildWorkEvent::storable));
}

#[test]
fn what_is_not_acted_on_is_acknowledged_and_not_kept() {
    let ask = json!({"ask": {"id": "ask_1", "kind": "question"}, "pass_reason": "no_access"});
    let renamed = json!({"id": WORKSPACE, "revision": 9, "fields": ["name"], "state": "active"});
    let created = json!({"id": WORKSPACE, "revision": 1, "fields": [], "state": "active",
        "stopped": true});
    let theirs = json!({"id": AGENT, "revision": 4, "fields": [], "runtime_id": OTHER_RUNTIME,
        "external_id": "x", "state": "active"});
    let their_connection = json!({"runtime_id": OTHER_RUNTIME, "revision": 2, "scopes": [],
        "connected": true, "delivery_state": "healthy"});
    let ignored = [
        // Kinds from later drafts of the contract, and one nobody knows.
        event(
            "evt_1",
            "work_item.unrouted",
            json!({"work_item": work_item()}),
        ),
        event(
            "evt_2",
            "work_item.unclaimed",
            json!({"work_item": work_item()}),
        ),
        event(
            "evt_3",
            "work_item.teleported",
            json!({"anything": [1, {"at": null}]}),
        ),
        // An ask about no work item, and usage that names no spend.
        event("evt_4", "ask.created", ask),
        event(
            "evt_5",
            "run.progressed",
            json!({"usage": {"input_tokens": 1}}),
        ),
        // A run that began, a run of another runtime, a move with no run.
        event("evt_6", "work_item.moved", moved(json!(RUNTIME), "active")),
        event(
            "evt_7",
            "work_item.moved",
            moved(json!(OTHER_RUNTIME), "expired"),
        ),
        event("evt_8", "work_item.moved", moved(Value::Null, "revoked")),
        event(
            "evt_9",
            "work_item.moved",
            json!({"work_item": work_item(), "from": "queued",
            "cause": "cancel", "run": null}),
        ),
        // Another runtime's agent and connection.
        event("evt_10", "agent.updated", theirs),
        event("evt_11", "connection.updated", their_connection),
        // A workspace changed in some other way, or only just created.
        event("evt_12", "workspace.updated", renamed),
        event("evt_13", "workspace.created", created),
    ];
    let read = batch(&ignored);
    assert_eq!(read.events, vec![]);
    assert_eq!((read.ignored, read.unreadable), (ignored.len(), 0));
}

#[test]
fn a_state_guild_adds_later_is_kept_as_it_is_named() {
    let read = batch(&[event(
        "evt_1",
        "work_item.moved",
        moved(json!(RUNTIME), "withdrawn_by_policy"),
    )]);
    let GuildWorkChange::RunEnded { state, .. } = &read.events[0].change else {
        panic!("a run that ended")
    };
    assert_eq!(state, "withdrawn_by_policy");
}

#[test]
fn a_value_guild_adds_later_fails_neither_its_event_nor_its_batch() {
    // Who did something, what a party is, how work stood and what moved
    // it, how an Agent or a connection stands: each a value this version
    // has never seen, in the events it acts on.
    let later = json!({"type": "squad", "id": "sqd_01kd2yq6v8w3x5z7a9b1c2d3e7"});
    let mut offer = event("evt_1", "work_item.offered", offered());
    offer["actortype"] = json!("automation");
    offer["data"]["actor"] = json!({"kind": "automation", "id": "aut_1"});
    offer["data"]["candidates"] = json!([later, {"type": "agent", "id": AGENT}]);
    offer["data"]["work_item"]["status"] = json!("triaged");
    offer["data"]["work_item"]["priority"] = json!("whenever");
    offer["data"]["work_item"]["assignee"] = later.clone();
    let mut ended = event(
        "evt_2",
        "work_item.moved",
        moved(json!(RUNTIME), "superseded"),
    );
    ended["actortype"] = json!("automation");
    ended["data"]["from"] = json!("triaged");
    ended["data"]["cause"] = json!("a_cause_from_later");
    ended["data"]["failure_code"] = json!("a_code_from_later");
    ended["data"]["run"]["holder"] = later.clone();
    let agent = json!({"id": AGENT, "revision": 5, "fields": ["state", "a_field_from_later"],
        "runtime_id": RUNTIME, "state": "suspended", "owner": later,
        "supports": ["a_feature_from_later"]});
    let connection = json!({"runtime_id": RUNTIME, "revision": 3,
        "scopes": ["a_scope_from_later"], "connected": true, "delivery_state": "throttled"});
    let stopped = json!({"id": WORKSPACE, "revision": 9, "fields": ["stopped"],
        "state": "frozen", "stopped": true, "stopped_by": {"kind": "automation"}});
    let read = batch(&[
        offer,
        ended,
        event("evt_3", "agent.updated", agent),
        event("evt_4", "connection.updated", connection),
        event("evt_5", "workspace.updated", stopped),
        // A kind of event from later, among them.
        event("evt_6", "squad.updated", json!({"kind": "automation"})),
    ]);
    let expected = vec![
        kept(
            "evt_1",
            GuildWorkChange::WorkOffered {
                work_item_id: WORK.into(),
                candidates: vec![AGENT.into()],
            },
        ),
        kept(
            "evt_2",
            GuildWorkChange::RunEnded {
                work_item_id: WORK.into(),
                run_id: RUN.into(),
                state: "superseded".into(),
            },
        ),
        // How the Agent stands is asked of Guild, not read from this.
        kept(
            "evt_3",
            GuildWorkChange::AgentChanged {
                agent_id: AGENT.into(),
            },
        ),
        kept("evt_4", GuildWorkChange::ConnectionChanged),
        kept(
            "evt_5",
            GuildWorkChange::WorkspaceStopChanged { stopped: true },
        ),
    ];
    assert_eq!((read.ignored, read.unreadable), (1, 0));
    assert_eq!(read.events, expected);
    assert!(read.events.iter().all(GuildWorkEvent::storable));
}

#[test]
fn only_this_runtimes_agents_among_the_candidates_are_kept() {
    let mut data = offered();
    data["candidates"] = json!([
        {"type": "member", "id": "mem_01kd2yq6v8w3x5z7a9b1c2d3e7"},
        {"type": "agent", "id": AGENT},
        {"type": "agent"},
        {"type": "agent", "id": 7},
        {"type": "agent", "id": "agt second"},
        "agt_bare",
        {"type": "agent", "id": "agt_2", "more": {"than": "ids"}},
    ]);
    let read = batch(&[event("evt_1", "work_item.offered", data)]);
    let GuildWorkChange::WorkOffered { candidates, .. } = &read.events[0].change else {
        panic!("an offer")
    };
    assert_eq!(candidates, &[AGENT, "agt_2"]);

    // More than can be kept: the first hundred are.
    let many: Vec<Value> = (0..150)
        .map(|n| json!({"type": "agent", "id": format!("agt_{n}")}))
        .collect();
    let mut data = offered();
    data["candidates"] = many.into();
    let read = batch(&[event("evt_1", "work_item.offered", data)]);
    let GuildWorkChange::WorkOffered { candidates, .. } = &read.events[0].change else {
        panic!("an offer")
    };
    assert_eq!(candidates.len(), MAX_OFFER_CANDIDATES);
    assert!(read.events[0].storable());
}

#[test]
fn an_element_that_cannot_be_read_is_counted_and_the_rest_of_its_batch_is_kept() {
    let good = event("evt_good", "work_item.offered", offered());
    let without = |field: &str| {
        let mut event = good.clone();
        event.as_object_mut().unwrap().remove(field);
        event
    };
    let with = |field: &str, value: Value| {
        let mut event = good.clone();
        event[field] = value;
        event
    };
    let offer = |change: fn(&mut Value)| {
        let mut data = offered();
        change(&mut data);
        event("evt_offer", "work_item.offered", data)
    };
    let ended = |change: fn(&mut Value)| {
        let mut data = moved(json!(RUNTIME), "revoked");
        change(&mut data);
        event("evt_moved", "work_item.moved", data)
    };
    let agent = json!({"revision": 4, "fields": [], "runtime_id": RUNTIME, "state": "active"});
    let unreadable = [
        json!(null),
        json!(7),
        json!("evt_text"),
        json!([good.clone()]),
        json!({}),
        without("id"),
        without("type"),
        without("workspaceid"),
        with("id", json!(7)),
        with("id", json!("")),
        with("id", json!("evt with spaces")),
        with("id", json!("e".repeat(129))),
        with("type", json!(["work_item.offered"])),
        with("workspaceid", json!({"id": WORKSPACE})),
        with("workspaceid", json!("")),
        with("workspaceid", json!("wsp with spaces")),
        with("workspaceid", json!("w".repeat(129))),
        offer(|data| data["work_item"] = json!(WORK)),
        offer(|data| data["work_item"]["id"] = json!(null)),
        offer(|data| data["candidates"] = json!([])),
        offer(|data| data["candidates"] = json!({"type": "agent", "id": AGENT})),
        offer(|data| data["candidates"] = json!([{"type": "member", "id": "mem_1"}])),
        ended(|data| data["run"]["id"] = json!(null)),
        ended(|data| data["run"]["state"] = json!("not a state")),
        ended(|data| data["work_item"] = json!({})),
        event("evt_agent", "agent.updated", agent),
    ];
    for element in &unreadable {
        let read = batch(&[good.clone(), element.clone(), good.clone()]);
        assert_eq!(read.events.len(), 2, "{element}");
        assert_eq!((read.ignored, read.unreadable), (0, 1), "{element}");
    }
}

#[test]
fn what_surrounds_the_fields_this_service_reads_changes_nothing() {
    let plain = batch(&[event("evt_1", "work_item.offered", offered())]);
    // Fields nobody here knows, at every level, and times with fractions.
    let mut rich = event("evt_1", "work_item.offered", offered());
    rich["time"] = json!("2026-12-22T10:00:00.123456789+08:00");
    rich["traceparent"] = json!("00-aa-bb-01");
    rich["data"]["offer"] = json!(18446744073709551615_u64);
    rich["data"]["usage"] = json!({"input_tokens": 3});
    rich["data"]["work_item"]["due_at"] = json!("2027-01-01T00:00:00.5Z");
    rich["data"]["work_item"]["labels"] = json!(["a", {"b": [null]}]);
    rich["data"]["candidates"][0]["display"] = json!({"name": "ignored"});
    assert_eq!(batch(&[rich]), plain);

    // Without a place among its workspace's events, or with one that is
    // not a number, the event is kept without one.
    for sequence in [
        Value::Null,
        json!(42),
        json!("forty-two"),
        json!("-1"),
        json!(""),
    ] {
        let mut event = event("evt_1", "work_item.offered", offered());
        event["sequence"] = sequence.clone();
        let read = batch(&[event]);
        assert_eq!(read.events[0].sequence, None, "{sequence}");
    }
}

#[test]
fn only_a_json_array_is_a_batch() {
    for body in [
        &b""[..],
        b"null",
        b"{}",
        b"\"[]\"",
        b"[",
        b"[{]",
        b"[]]",
        b"{\"events\":[]}",
        b"\xff\xfe",
    ] {
        assert_eq!(decode(body, RUNTIME), None, "{body:?}");
    }
    assert_eq!(decode(b"[]", RUNTIME), Some(Batch::default()));
    assert_eq!(decode(b" [ ] \n", RUNTIME), Some(Batch::default()));

    // A full batch: a hundred events, all kept, in the order they came.
    let hundred: Vec<Value> = (0..100)
        .map(|n| event(&format!("evt_{n:03}"), "work_item.offered", offered()))
        .collect();
    let read = batch(&hundred);
    assert_eq!(read.events.len(), 100);
    let ids: Vec<&str> = read
        .events
        .iter()
        .map(|event| event.event_id.as_str())
        .collect();
    assert!(ids.windows(2).all(|pair| pair[0] < pair[1]));
}

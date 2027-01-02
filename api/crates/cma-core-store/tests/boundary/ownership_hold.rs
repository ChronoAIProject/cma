use cma_core_store::agent_failure_pacing::ownership::{
    discovery, hint_is_current, holds,
    rules::{hint_accepted, observation_named, HoldHint},
    FIELD,
};
use layer2_core::sandbox::{lifecycle::SandboxStatus, Agent, AgentStatus, RuntimeBinding, Sandbox};
use mongodb::bson::{doc, Bson, DateTime, Document};

const OBSERVED: i64 = 1_000;
const UNTIL: i64 = 61_000;

fn at(millis: i64) -> DateTime {
    DateTime::from_millis(millis)
}

fn held() -> (Agent, Sandbox, Document) {
    let mut agent = super::retained_decisions::agent();
    agent.conversation.conversation_id = Some("conversation".into());
    let mut sandbox = super::retained_decisions::sandbox();
    sandbox.status = SandboxStatus::Active;
    sandbox.retired_at = None;
    sandbox.runtime = Some(RuntimeBinding {
        boot_id: Some("boot".into()),
        runtime_id: "runtime".into(),
        runtime_version: "version".into(),
        provision_generation: Some(2),
        bound_at: "2026-09-05T00:00:00Z".into(),
    });
    let row = doc! {
        "agent_command_admission_fence": 3_i64,
        FIELD: {
            "version": 1_i64,
            "observation": "a".repeat(64),
            "reason": "capability_missing",
            "key": {
                "owner": agent.owner.as_str(),
                "sandbox": agent.sandbox_id.as_str(),
                "workspace": agent.workspace_id.as_str(),
                "worktree": agent.worktree_id.as_str(),
                "conversation": "conversation",
                "generation": 4_i64,
                "ready_at": &agent.work.ready_at,
                "attempts": i64::from(agent.work.attempts),
                "command_generation": 3_i64,
                "runtime_id": "runtime",
                "boot_id": "boot",
                "runtime_version": "version",
                "provision_generation": 2_i64,
                "bound_at": "2026-09-05T00:00:00Z",
                "high_water": i64::try_from(sandbox.lifecycle.runtime_generation_high_water).unwrap(),
            },
            "owner_protocol": 1_i64,
            "receiver_lease_ms": 10_000_i64,
            "retry_classifier_version": 1_i64,
            "observed_at": at(OBSERVED),
            "until": at(UNTIL),
            "owner_epoch": 1_i64,
            "claimed_revision": 2_i64,
        },
    };
    (agent, sandbox, row)
}

#[test]
fn a_current_hint_holds_only_its_exact_agent() {
    let (agent, sandbox, row) = held();
    for (now, expected) in [
        (OBSERVED - 1, false),
        (OBSERVED, true),
        (UNTIL - 1, true),
        (UNTIL, false),
    ] {
        assert_eq!(hint_is_current(&row, at(now)), expected, "{now}");
        assert_eq!(holds(&row, &agent, &sandbox, at(now)), expected, "{now}");
    }
    assert!(!holds(&Document::new(), &agent, &sandbox, at(OBSERVED)));
}

#[test]
fn any_changed_custody_ends_the_hold() {
    let (agent, sandbox, row) = held();
    let agents: [fn(&mut Agent); 9] = [
        |agent| agent.owner = layer2_core::SubjectId("other".into()),
        |agent| agent.sandbox_id = layer2_core::SandboxId("other".into()),
        |agent| agent.workspace_id = layer2_core::WorkspaceId("other".into()),
        |agent| agent.worktree_id = layer2_core::WorktreeId("other".into()),
        |agent| agent.conversation.conversation_id = Some("other".into()),
        |agent| agent.conversation.runtime_generation = Some(5),
        |agent| agent.work.attempts += 1,
        |agent| agent.status = AgentStatus::Stopping,
        |agent| agent.deleted_at = Some("2026-09-05T00:31:00Z".into()),
    ];
    for (index, change) in agents.into_iter().enumerate() {
        let mut agent = agent.clone();
        change(&mut agent);
        assert!(
            !holds(&row, &agent, &sandbox, at(OBSERVED)),
            "Agent {index}"
        );
    }
    let sandboxes: [fn(&mut Sandbox); 6] = [
        |sandbox| sandbox.status = SandboxStatus::Paused,
        |sandbox| sandbox.runtime = None,
        |sandbox| sandbox.runtime.as_mut().unwrap().boot_id = None,
        |sandbox| sandbox.runtime.as_mut().unwrap().runtime_id = "other".into(),
        |sandbox| sandbox.runtime.as_mut().unwrap().provision_generation = Some(3),
        |sandbox| sandbox.lifecycle.runtime_generation_high_water += 1,
    ];
    for (index, change) in sandboxes.into_iter().enumerate() {
        let mut sandbox = sandbox.clone();
        change(&mut sandbox);
        assert!(
            !holds(&row, &agent, &sandbox, at(OBSERVED)),
            "Sandbox {index}"
        );
    }
    let mut admitted = row.clone();
    admitted.insert("agent_command_admission_fence", 4_i64);
    assert!(!holds(&admitted, &agent, &sandbox, at(OBSERVED)));
}

#[test]
fn stored_hints_outside_the_known_format_do_not_hold() {
    let (agent, sandbox, row) = held();
    let changed = |edit: &dyn Fn(&mut Document)| {
        let mut row = row.clone();
        edit(row.get_document_mut(FIELD).unwrap());
        holds(&row, &agent, &sandbox, at(OBSERVED))
    };
    assert!(changed(&|_| {}));
    for (field, value) in [
        ("version", Bson::Int64(2)),
        ("retry_classifier_version", Bson::Int64(2)),
        ("owner_protocol", Bson::Int64(2)),
        ("receiver_lease_ms", Bson::Int64(9_999)),
        ("owner_epoch", Bson::Int64(0)),
        ("claimed_revision", Bson::Int64(0)),
        ("observation", Bson::String("A".repeat(64))),
        ("reason", Bson::String("another".into())),
        ("until", Bson::DateTime(at(UNTIL + 1))),
        ("unknown", Bson::Boolean(true)),
    ] {
        assert!(
            !changed(&|hint| {
                hint.insert(field, value.clone());
            }),
            "{field}"
        );
    }
    assert!(!changed(&|hint| {
        hint.get_document_mut("key").unwrap().remove("boot_id");
    }));
    assert!(changed(&|hint| {
        hint.insert("observation", "67e55044-10b1-426f-9247-bb680e5fe0c8");
    }));
}

#[test]
fn disabled_hints_add_no_discovery_stage() {
    let now = Bson::String("$$NOW".into());
    assert!(discovery::filter(false, &now).is_empty());
    let stages = discovery::filter(true, &now);
    let names: Vec<_> = stages
        .iter()
        .map(|stage| stage.keys().next().unwrap().as_str())
        .collect();
    assert_eq!(names, ["$lookup", "$set", "$match", "$unset"]);
}

#[test]
fn an_enabled_hint_is_checked_with_the_reader_bounds() {
    let now = Bson::from(at(5));
    let checks = discovery::active(&now);
    let checks = checks.get_array("$and").unwrap();
    let has = |expected: Document| checks.contains(&Bson::from(expected));
    let path = |field: &str| format!("${FIELD}{field}");
    let text = |path: &str| {
        doc! {"$cond": [{"$in": [{"$type": path}, ["string"]]}, path, ""]}
    };

    assert!(has(doc! {"$eq": [{"$size": {"$objectToArray": {"$cond": [
        {"$in": [{"$type": path("")}, ["object"]]}, path(""), {}
    ]}}}, 11]}));
    let owner = path(".key.owner");
    assert!(has(doc! {"$and": [
        {"$in": [{"$type": &owner}, ["string"]]},
        {"$gt": [{"$strLenBytes": text(&owner)}, 0]},
        {"$lte": [{"$strLenBytes": text(&owner)}, 512]},
    ]}));
    let attempts = path(".key.attempts");
    assert!(has(doc! {"$and": [
        {"$in": [{"$type": &attempts}, ["int", "long"]]},
        {"$gte": [&attempts, 0_i64]}, {"$lte": [&attempts, i64::from(u32::MAX)]},
    ]}));

    let stages = discovery::filter(true, &now);
    let keys = |stage: &Document| stage.keys().next().cloned().unwrap();
    assert_eq!(
        stages.iter().map(keys).collect::<Vec<_>>(),
        ["$lookup", "$set", "$match", "$unset"]
    );
    let held = stages[2]
        .get_document("$match")
        .and_then(|condition| condition.get_document("$expr"))
        .and_then(|condition| condition.get_array("$not"))
        .unwrap()[0]
        .as_document()
        .and_then(|all| all.get_array("$and").ok())
        .unwrap();
    // A missing stop reason counts as null, as in the reader.
    assert!(held.contains(&Bson::from(doc! {"$eq": [
        {"$ifNull": ["$record.requested_stop_reason", Bson::Null]}, Bson::Null
    ]})));
    // Every stored parent version keeps its own protocol and proof.
    let schema = "$_ownership_retry_parent.document_schema_version";
    let versions = held[10]
        .as_document()
        .and_then(|all| all.get_array("$and").ok())
        .unwrap();
    assert_eq!(
        versions[0],
        Bson::from(doc! {"$in": [{"$type": schema}, ["int", "long"]]})
    );
    let forms = versions[3]
        .as_document()
        .and_then(|any| any.get_array("$or").ok())
        .unwrap();
    assert_eq!(forms.len(), 4);
}

fn held_conditions() -> Vec<Bson> {
    let stages = discovery::filter(true, &Bson::from(at(5)));
    stages[2]
        .get_document("$match")
        .and_then(|condition| condition.get_document("$expr"))
        .and_then(|condition| condition.get_array("$not"))
        .unwrap()[0]
        .as_document()
        .and_then(|all| all.get_array("$and").ok())
        .unwrap()
        .clone()
}

#[test]
fn the_query_compares_every_key_field() {
    let held = held_conditions();
    let has = |expected: Document| held.contains(&Bson::from(expected));
    let key = |field: &str| format!("${FIELD}.key.{field}");
    let runtime = "$_ownership_retry_parent.record.runtime";
    for (field, stored) in [
        ("owner", "$record.owner".to_owned()),
        ("sandbox", "$record.sandbox_id".to_owned()),
        ("workspace", "$record.workspace_id".to_owned()),
        ("worktree", "$record.worktree_id".to_owned()),
        (
            "conversation",
            "$record.conversation.conversation_id".to_owned(),
        ),
        ("ready_at", "$record.work.ready_at".to_owned()),
        ("runtime_id", format!("{runtime}.runtime_id")),
        ("runtime_version", format!("{runtime}.runtime_version")),
        ("bound_at", format!("{runtime}.bound_at")),
        (
            "generation",
            "$record.conversation.runtime_generation".to_owned(),
        ),
        ("attempts", "$record.work.attempts".to_owned()),
    ] {
        assert!(has(doc! {"$eq": [key(field), stored]}), "{field}");
    }

    // Only two numbers count as zero without a column, and only the first must be a long.
    let command = "$agent_command_admission_fence";
    let high = "$_ownership_retry_parent.record.lifecycle.runtime_generation_high_water";
    let missing = |path: &str| doc! {"$in": [{"$type": path}, ["missing"]]};
    let number = |path: &str| {
        doc! {"$and": [
            {"$in": [{"$type": path}, ["int", "long"]]},
            {"$gte": [path, 0_i64]}, {"$lte": [path, i64::MAX]},
        ]}
    };
    for (field, stored) in [("command_generation", command), ("high_water", high)] {
        let current = doc! {"$cond": [missing(stored), 0_i64, stored]};
        assert!(has(doc! {"$eq": [key(field), current]}), "{field}");
    }
    let long = doc! {"$and": [{"$in": [{"$type": command}, ["long"]]}, number(command)]};
    assert!(has(doc! {"$or": [missing(command), long]}));
    assert!(has(doc! {"$or": [missing(high), number(high)]}));

    for field in ["boot_id", "provision_generation"] {
        let current = doc! {"$ifNull": [format!("{runtime}.{field}"), Bson::Null]};
        assert!(has(doc! {"$eq": [key(field), current]}), "{field}");
    }
}

#[test]
fn the_query_joins_only_the_exact_quiet_parent() {
    let held = held_conditions();
    let has = |expected: Document| held.contains(&Bson::from(expected));
    let parent = "$_ownership_retry_parent";
    let absent = |path: String| doc! {"$eq": [{"$ifNull": [path, Bson::Null]}, Bson::Null]};
    assert!(has(
        doc! {"$eq": [format!("{parent}.record.status"), "active"]}
    ));
    for (column, other) in [
        ("record.id", "$record.sandbox_id".to_owned()),
        ("record.owner", "$record.owner".to_owned()),
        ("_id", "$record.sandbox_id".to_owned()),
        ("owner", "$record.owner".to_owned()),
        ("revision", format!("{parent}.record.revision")),
    ] {
        assert!(
            has(doc! {"$eq": [format!("{parent}.{column}"), other]}),
            "{column}"
        );
    }
    for field in ["requested_stop_reason", "deleted_at"] {
        assert!(has(absent(format!("$record.{field}"))), "{field}");
    }
    let lifecycle = format!("{parent}.record.lifecycle");
    for work in [
        "checkpoint_capture",
        "runtime_update",
        "runtime_provision",
        "suspended_runtime",
        "home_recovery",
        "unpublished_recovery",
    ] {
        assert!(has(absent(format!("{lifecycle}.{work}"))), "{work}");
    }
    let verified = format!("{lifecycle}.retirement_archive.verified");
    assert!(has(doc! {"$or": [
        absent(format!("{lifecycle}.retirement_archive")),
        {"$ne": [{"$ifNull": [verified, Bson::Null]}, Bson::Null]},
    ]}));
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
fn a_reported_hint_names_only_its_fixed_fields() {
    let lines = Lines::default();
    let sink = lines.clone();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .without_time()
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(move || sink.clone())
        .finish();
    let _subscriber = tracing::subscriber::set_default(subscriber);
    let request = tracing::info_span!("request", payload = "private request text");
    let _entered = request.enter();
    let (agent, sandbox, row) = held();
    assert!(holds(&row, &agent, &sandbox, at(OBSERVED)));
    cma_core_store::agent_failure_pacing::ownership::hint_unavailable();

    let text = String::from_utf8(lines.0.lock().unwrap().clone()).unwrap();
    assert!(!text.contains("private request text"));
    let fields: Vec<serde_json::Value> = text
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap()["fields"].clone())
        .collect();
    assert_eq!(fields.len(), 2);
    assert_eq!(fields[0]["event"], "held");
    assert_eq!(fields[1]["event"], "unavailable");
    assert!(fields.iter().all(|line| line["phase"] == "challenge"));
}

#[test]
fn a_hint_needs_its_values_its_observation_and_its_key() {
    let hint = HoldHint {
        version: 1,
        classifier: 1,
        owner_protocol: 1,
        receiver_lease_ms: 10_000,
        owner_epoch: 1,
        claimed_revision: 1,
        observed_at_ms: OBSERVED,
        until_ms: UNTIL,
    };
    for bits in 0..8_u8 {
        let [values, observation, key] = [1, 2, 4].map(|bit| bits & bit != 0);
        let version = if values { 1 } else { 2 };
        let hint = HoldHint { version, ..hint };
        assert_eq!(
            hint_accepted(&hint, 1, 10_000, observation, key),
            bits == 7,
            "{bits}"
        );
    }
    let digits = "a".repeat(64);
    assert!(observation_named(digits.as_bytes(), false));
    assert!(observation_named(b"another", true));
    assert!(!observation_named(b"another", false));
}

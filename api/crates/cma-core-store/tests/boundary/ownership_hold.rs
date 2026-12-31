use cma_core_store::agent_failure_pacing::ownership::{discovery, hint_is_current, holds, FIELD};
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

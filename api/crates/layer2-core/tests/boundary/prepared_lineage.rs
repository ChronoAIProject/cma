use layer2_core::ids::{SandboxId, SubjectId};
use layer2_core::profiles::{AgentProfileSnapshot, WorkspaceProfileSnapshot};
use layer2_core::sandbox::{
    prepared_forward_lineage_matches, prepared_lineage_matches, prepared_rollback_lineage_matches,
    same_prepared_reservation, PreparedLineageRef, Sandbox, SandboxCredentialState, SandboxLimits,
    SandboxOrigin, SandboxSignInState, SandboxStatus, SandboxWorkState, WarmSandbox,
};
use serde_json::{json, Value};

const AT: &str = "2027-01-02T00:00:00Z";
const LATER: &str = "2027-01-02T00:01:00Z";

struct Retained {
    reservation: WarmSandbox,
    workspace: WorkspaceProfileSnapshot,
    agent: AgentProfileSnapshot,
}

impl Retained {
    fn view<'a>(&'a self, operation: &'a str) -> PreparedLineageRef<'a> {
        PreparedLineageRef {
            reserved: &self.reservation,
            ownership_operation: operation,
            workspace_profile: &self.workspace,
            agent_profile: &self.agent,
        }
    }
}

fn recorded_reservation() -> Value {
    let agent = json!({
        "id": "agp_prepared", "revision": 1, "digest": "agent-digest",
        "content": {
            "isolated_agent": true, "model": "fixture-model", "thinking_effort": "low",
            "permission_level": "guarded", "system_prompt": "original prompt",
            "skills": [{"source": "ornn", "id": "skl_prepared", "version": "v1"}]
        }
    });
    let workspace = json!({
        "id": "wsp_prepared", "revision": 2, "digest": "workspace-digest",
        "content": {
            "name": "workspace", "location": {"type": "directory", "name": "work"},
            "setup_commands": ["first", "second"],
            "agent_profiles": [{"id": agent["id"], "revision": agent["revision"]}]
        }
    });
    json!({
        "id": "sbx_prepared", "state": "claimed", "revision": 5,
        "created_at": AT, "updated_at": LATER,
        "runtime": {
            "runtime_id": "runtime", "runtime_version": "image", "provision_generation": 1,
            "boot_id": "12345678123456781234567812345678", "bound_at": AT
        },
        "home": {
            "request": {
                "volume_id": "volume", "sandbox_id": "sbx_prepared", "scope": "a".repeat(64),
                "policy": {"mode": "native_vct_full_home_v2", "storage_class": "storage", "capacity_gib": 64}
            },
            "released": false
        },
        "installed_request_sha256": "b".repeat(64),
        "workspaces": [{
            "id": "wks_prepared", "resolved_commit": "commit", "setup_ready": true,
            "agents": [
                {
                    "id": "agt_first", "worktree_id": "wkt_first", "conversation_id": "conv_first",
                    "skills": [{
                        "source": "ornn", "id": "skl_prepared", "name": "skill",
                        "version": "v1", "archive_sha256": "c".repeat(64)
                    }]
                },
                {"id": "agt_second", "worktree_id": "wkt_second", "skills": []}
            ]
        }],
        "plan": {
            "profile": {
                "id": "sbp_prepared", "revision": 3, "digest": "sandbox-digest",
                "always_on": false,
                "content": {
                    "cpu_millis": 1000, "memory_mib": 2048, "agent_provider": "codex",
                    "model_access": "chronoai_managed", "max_workspaces": 4,
                    "max_agents_per_workspace": 4,
                    "workspace_profiles": [{"id": workspace["id"], "revision": workspace["revision"]}]
                }
            },
            "workspaces": [{"profile": workspace, "agents": [agent]}],
            "reaches": ["alpha", "beta"], "runtime_version": "image",
            "execution": {"command_timeout_seconds": 60, "total_timeout_seconds": 120, "clone_depth": 50}
        }
    })
}

fn recorded_lineage() -> Retained {
    let reservation: WarmSandbox = serde_json::from_value(recorded_reservation()).unwrap();
    let workspace = reservation.plan.workspaces[0].profile.clone();
    let agent = reservation.plan.workspaces[0].agents[0].clone();
    Retained {
        reservation,
        workspace,
        agent,
    }
}

fn parent(reservation: &WarmSandbox) -> Sandbox {
    let mut lifecycle = layer2_core::sandbox::SandboxLifecycleMetadata::default();
    lifecycle.home = reservation.home.clone();
    Sandbox {
        id: SandboxId("sbx_prepared".into()),
        owner: SubjectId("owner".into()),
        name: "prepared".into(),
        origin: SandboxOrigin::Lifecycle {
            operation_id: "create".into(),
        },
        profile: reservation.plan.profile.clone(),
        status: SandboxStatus::Provisioning,
        failure: None,
        runtime: reservation.runtime.clone(),
        credential: SandboxCredentialState {
            source: Default::default(),
            service_grants: vec![],
            service_scope: None,
            reaches: vec![],
            key_generation: 0,
            delivered: false,
            current: None,
            pending: None,
            revoke_debt: vec![],
            sign_in: SandboxSignInState::NotRequired,
        },
        work: SandboxWorkState::settled(AT.into()),
        limits: SandboxLimits {
            max_workspaces: 4,
            max_agents_per_workspace: 4,
        },
        lifecycle,
        last_activity_at: AT.into(),
        created_at: AT.into(),
        updated_at: LATER.into(),
        retired_at: None,
        purge_after: None,
        revision: 7,
    }
}

#[test]
fn actual_reservation_compares_home_and_complete_ordered_records() {
    let value = recorded_reservation();
    let original: WarmSandbox = serde_json::from_value(value.clone()).unwrap();
    let restored =
        serde_json::from_slice::<WarmSandbox>(&serde_json::to_vec(&original).unwrap()).unwrap();
    assert!(same_prepared_reservation(&original, &restored));
    assert!(same_prepared_reservation(&restored, &original));

    for (path, replacement) in [
        ("/home/released", json!(true)),
        ("/home", Value::Null),
        ("/revision", json!(6)),
        ("/updated_at", json!(AT)),
        ("/runtime/bound_at", json!(LATER)),
        ("/installed_request_sha256", json!("d".repeat(64))),
        ("/workspaces/0/resolved_commit", json!("other-commit")),
        ("/workspaces/0/setup_ready", json!(false)),
        ("/workspaces/0/agents/1/skills", Value::Null),
        ("/plan/reaches", json!(["beta", "alpha"])),
        ("/plan/execution/clone_depth", json!(51)),
        (
            "/plan/workspaces/0/profile/content/setup_commands",
            json!(["second", "first"]),
        ),
        (
            "/plan/workspaces/0/agents/0/content/system_prompt",
            json!("another prompt"),
        ),
        ("/plan/profile/content/cpu_millis", json!(1500)),
    ] {
        let mut changed = value.clone();
        *changed.pointer_mut(path).unwrap() = replacement;
        let changed: WarmSandbox = serde_json::from_value(changed).unwrap();
        assert_ne!(original, changed, "{path}");
        assert!(!same_prepared_reservation(&original, &changed), "{path}");
        assert!(!same_prepared_reservation(&changed, &original), "{path}");
    }

    let mut reordered = restored.clone();
    reordered.workspaces[0].agents.swap(0, 1);
    assert!(!same_prepared_reservation(&original, &reordered));

    let mut extra_tail = restored;
    let skills = extra_tail.workspaces[0].agents[0].skills.as_mut().unwrap();
    let last = skills[0].clone();
    skills.push(last);
    assert!(!same_prepared_reservation(&original, &extra_tail));
    assert!(!same_prepared_reservation(&extra_tail, &original));
}

#[test]
fn retained_lineage_requires_presence_original_operation_and_full_owned_profiles() {
    let expected = recorded_lineage();
    let mut held = recorded_lineage();
    assert!(prepared_lineage_matches(
        expected.view("create"),
        Some(held.view("create"))
    ));
    assert!(!prepared_lineage_matches(expected.view("create"), None));
    assert!(!prepared_lineage_matches(
        expected.view("create"),
        Some(held.view("other"))
    ));

    held.agent.content.system_prompt.push_str(" changed");
    assert_eq!(expected.agent.digest, held.agent.digest);
    assert!(!prepared_lineage_matches(
        expected.view("create"),
        Some(held.view("create"))
    ));
    let mut held = recorded_lineage();
    held.workspace.content.setup_commands.reverse();
    assert_eq!(expected.workspace.digest, held.workspace.digest);
    assert!(!prepared_lineage_matches(
        expected.view("create"),
        Some(held.view("create"))
    ));
}

#[test]
fn forward_and_rollback_bind_the_original_parent_fields_for_each_phase() {
    let lineage = recorded_lineage();
    let expected = parent(&lineage.reservation);
    let forward = |current: &Sandbox| {
        prepared_forward_lineage_matches(
            &expected,
            current,
            lineage.view("create"),
            Some(lineage.view("create")),
        )
    };
    let rollback = |current: &Sandbox| {
        prepared_rollback_lineage_matches(
            &expected,
            current,
            lineage.view("create"),
            lineage.view("create"),
        )
    };
    assert!(forward(&expected));
    assert!(rollback(&expected));
    assert!(!prepared_forward_lineage_matches(
        &expected,
        &expected,
        lineage.view("create"),
        None
    ));

    let mut current = expected.clone();
    current.owner = SubjectId("other-owner".into());
    assert!(!forward(&current));
    assert!(rollback(&current));

    let mut current = expected.clone();
    current.origin = SandboxOrigin::Trigger {
        launch_id: "create".into(),
    };
    assert!(!forward(&current));
    current.origin = expected.origin.clone();
    current.profile.content.memory_mib += 1;
    assert!(!forward(&current));

    let mut current = expected.clone();
    current.lifecycle.home.as_mut().unwrap().released = true;
    assert!(!forward(&current));
    assert!(!rollback(&current));

    let mut current = expected.clone();
    current.revision += 1;
    assert!(!rollback(&current));
    current.revision = expected.revision;
    current.runtime.as_mut().unwrap().bound_at = LATER.into();
    assert!(!rollback(&current));
}

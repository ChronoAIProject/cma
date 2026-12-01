use super::*;
use layer3_adapter::wire::v4::WorktreeTarget;

#[test]
fn v4_workspace_inventory_refuses_omitted_and_foreign_slot_lineage() {
    let home =
        std::env::temp_dir().join(format!("cma-workspace-inventory-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&home).unwrap();
    let config = crate::config::RuntimeConfig::for_test(home.clone());
    let active = AgentSlot::new("owned-live");
    let stopped = AgentSlot::new("owned-stopped");
    let successor = AgentSlot::new("successor");
    for (slot, workspace) in [
        (&active, "original"),
        (&stopped, "original"),
        (&successor, "replacement"),
    ] {
        SlotBinding {
            slot: slot.clone(),
            workspace: workspace.into(),
            worktree: WorktreeTarget {
                workspace: "project".into(),
                name: slot.as_str().into(),
            },
            operation: "a".repeat(64),
            resources: None,
            home_identity: None,
            home_plan_digest: None,
            home_adoption: None,
            worktree_identity: None,
            worktree_stage_attempt: 0,
            registration: None,
            conversation: None,
            writer: None,
        }
        .write(&config)
        .unwrap();
    }
    let request = RemoveWorkspacePayload {
        rt_op_id: "b".repeat(64),
        workspace_id: "original".into(),
        name: "project".into(),
        agent_slots: vec![active.clone(), stopped.clone()],
    };
    let known = workspace_slot_bindings(&config, &request).unwrap();
    let absent = BTreeSet::new();
    assert!(verify_inventory(
        &known,
        &requested_slots(&request.agent_slots).unwrap(),
        &absent
    )
    .is_ok());
    assert!(verify_inventory(&known, &BTreeSet::from([active.clone()]), &absent).is_err());
    assert!(verify_inventory(
        &known,
        &BTreeSet::from([active.clone(), stopped.clone(), AgentSlot::new("unknown")]),
        &absent,
    )
    .is_err());
    assert!(verify_inventory(
        &known,
        &BTreeSet::from([active, stopped, successor]),
        &absent
    )
    .is_err());
    fs::remove_dir_all(home).unwrap();
}

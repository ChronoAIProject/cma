use cma_sandbox_domain::rotation_records::{SandboxRotationAgentIdentity, SandboxRotationIdentity};
use cma_sandbox_domain::SandboxModelError;
use cma_types::{AgentId, SandboxId, SandboxProfileId, SubjectId, WorkspaceId, WorktreeId};

#[test]
fn rotation_rejects_wrong_identity_and_duplicate_participants() {
    let participant = |agent: &str, conversation: &str| SandboxRotationAgentIdentity {
        agent_id: AgentId(agent.into()),
        workspace_id: WorkspaceId("workspace".into()),
        worktree_id: WorktreeId("worktree".into()),
        conversation_id: conversation.into(),
    };
    let held = SandboxRotationIdentity {
        sandbox_id: SandboxId("sandbox".into()),
        owner: SubjectId::new("owner"),
        profile_id: SandboxProfileId("profile".into()),
        profile_revision: 1,
        profile_digest: "a".repeat(64),
        agents: vec![participant("A", "conversation A"), participant("箱", "conversation B")],
    };
    assert_eq!(held.validate(), Ok(()));
    let edits: [fn(&mut SandboxRotationIdentity); 8] = [
        |row| row.profile_revision = 0,
        |row| row.profile_digest.make_ascii_uppercase(),
        |row| row.sandbox_id = SandboxId("\u{2003}".into()),
        |row| row.agents[1].workspace_id = WorkspaceId("\u{2003}".into()),
        |row| row.agents[1].conversation_id = "é".repeat(257),
        |row| row.agents[1].agent_id = AgentId("A".into()),
        |row| row.agents[1].conversation_id = row.agents[0].conversation_id.clone(),
        |row| row.agents.reverse(),
    ];
    for edit in edits {
        let mut changed = held.clone();
        edit(&mut changed);
        assert_eq!(
            changed.validate(),
            Err(SandboxModelError::invalid_value("sandbox.rotation.identity")),
        );
    }

    let mut exact_limit = held;
    exact_limit.agents[1].conversation_id = "é".repeat(256);
    assert_eq!(exact_limit.validate(), Ok(()));
}

#[test]
fn rotation_accounting_keeps_exact_replays_and_refuses_without_mutation() {
    use cma_runtime_wire::checkpoint::{CheckpointReceipt, WriterState};
    use cma_sandbox_domain::checkpoint::SandboxCheckpointRef;
    use cma_sandbox_domain::rotation_records::{
        SandboxRotationAccounting, SandboxRotationAccountingOutcome,
    };

    let epoch = "1970-01-01T00:00:00Z";
    let next = "1970-01-01T00:00:01Z";
    let later = "1970-01-01T00:00:02Z";
    let invalid = SandboxModelError::invalid_value("sandbox.rotation.accounting");
    let retained = |rotations, rotated_at: Option<&str>| SandboxRotationAccounting {
        rotations,
        rotated_at: rotated_at.map(str::to_owned),
    };
    for mut corrupt in [
        retained(0, Some(epoch)),
        retained(1, None),
        retained(1, Some("1970-01-01T00:00:00+00:00")),
    ] {
        let original = corrupt.clone();
        assert_eq!(corrupt.validate(), Err(invalid.clone()));
        assert_eq!(corrupt.account_at(next), Err(invalid.clone()));
        assert_eq!(corrupt, original);
    }

    let checkpoint = SandboxCheckpointRef::seal(
        &CheckpointReceipt {
            epoch: 1,
            object_reference: "fixture-checkpoint".into(),
            sha256: "b".repeat(64),
            writers: WriterState::Held,
        },
        &[],
        epoch,
    )
    .unwrap();
    let mut accounting = SandboxRotationAccounting::default();
    assert_eq!(
        accounting.account(&checkpoint),
        Ok(SandboxRotationAccountingOutcome::Accounted { rotations: 1 }),
    );
    assert_eq!(accounting, retained(1, Some(epoch)));

    assert_eq!(
        accounting.account_at(next),
        Ok(SandboxRotationAccountingOutcome::Accounted { rotations: 2 }),
    );
    assert_eq!(accounting.account_at(epoch), Err(invalid.clone()));
    assert_eq!(accounting, retained(2, Some(next)));

    let mut exhausted = retained(u32::MAX, Some(next));
    assert_eq!(
        exhausted.account_at(next),
        Ok(SandboxRotationAccountingOutcome::AlreadyAccounted),
    );
    assert_eq!(exhausted.account_at(epoch), Err(invalid.clone()));
    assert_eq!(exhausted.account_at(later), Err(invalid.clone()));
    assert_eq!(exhausted.account_at("invalid"), Err(invalid));
    assert_eq!(exhausted, retained(u32::MAX, Some(next)));
}

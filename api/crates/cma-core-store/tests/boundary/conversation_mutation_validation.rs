use cma_core_store::conversation_mutation_validation::{rules::*, *};
use layer2_core::{
    profiles::{SkillRef, SkillSource},
    sandbox::{
        agent_live_skills::{is_install_admission, AgentSkillAdmissionOrigin},
        store::{AgentConversationMutation, SandboxStoreError},
        Agent, AgentLogKind, AgentOrigin, AgentSkillInstallation, AgentStatus, AgentStopReason,
        TypedFailure,
    },
    RuntimeCapabilities, RuntimeCapability, SkillId, SubjectId,
};

use super::retained_decisions::agent;

#[test]
fn append_advances_exact_coordinates_and_preserves_overflow_precedence() {
    let at = |revision, last| Cursor { revision, last };
    assert_eq!(advance(at(6, 11), Some(3)), Advance::Candidate(at(7, 14)));
    let full = at(u64::MAX, u64::MAX);
    assert_eq!(advance(full, None), Advance::SequenceConflict);
    assert_eq!(advance(full, Some(1)), Advance::RevisionConflict);
    assert_eq!(advance(at(6, u64::MAX), Some(1)), Advance::SequenceConflict);
    assert_eq!(
        advance(at(6, u64::MAX), Some(0)),
        Advance::Candidate(at(7, u64::MAX))
    );
}

#[test]
fn an_absent_text_equals_only_an_absent_text() {
    assert!(same_text(None, None));
    assert!(same_text(Some("a"), Some("a")));
    assert!(!same_text(None, Some("")));
    assert!(!same_text(Some(""), None));
    assert!(!same_text(Some("a"), Some("A")));
}

#[test]
fn append_needs_the_exact_live_conversation_observation() {
    let at = |revision, last| Cursor { revision, last };
    let compare = |events, actual_last, live, stored, proposed| {
        observed(
            Input {
                time_valid: true,
                generation: 7,
                events,
            },
            Observed {
                cursor: at(4, 6),
                actual_last,
                live,
                conversation: stored,
            },
            Replacement {
                cursor: at(5, 8),
                live: true,
                conversation: proposed,
            },
            at(4, 6),
            at(5, 8),
        )
    };
    assert!(compare(2, 6, true, Some("one"), Some("one")));
    assert!(compare(2, 6, true, None, None));
    assert!(!compare(0, 6, true, Some("one"), Some("one")));
    assert!(!compare(2, 7, true, Some("one"), Some("one")));
    assert!(!compare(2, 6, false, Some("one"), Some("one")));
    assert!(!compare(2, 6, true, Some("one"), Some("two")));
    assert!(!compare(2, 6, true, None, Some("one")));
    assert!(!compare(2, 6, true, Some("one"), None));
}

#[test]
fn both_heads_must_keep_the_requested_runtime_generation() {
    assert!(generation(5, Some(5), Some(5)));
    assert!(!generation(5, Some(5), Some(6)));
    assert!(!generation(5, Some(4), Some(5)));
    assert!(!generation(5, None, Some(5)));
    assert!(!generation(5, None, None));
}

fn refused(change: impl FnOnce(&mut Agent)) {
    let current = agent();
    let mut next = current.clone();
    change(&mut next);
    assert_ne!(current, next);
    assert!(!keeps_retained_values(&current, &next));
    assert!(!keeps_retained_values(&next, &current));
}

#[test]
fn append_cannot_change_its_owner_or_ancestry() {
    let current = agent();
    assert!(keeps_retained_values(&current, &current));
    refused(|next| next.id.0 = "agt_other".into());
    refused(|next| next.worktree_id.0 = "wkt_other".into());
    refused(|next| next.workspace_id.0 = "wks_other".into());
    refused(|next| next.sandbox_id.0 = "sbx_other".into());
    refused(|next| next.owner = SubjectId("other".into()));
    refused(|next| next.creation_key = "other".into());
    refused(|next| next.creation_fingerprint = "e".repeat(64));
}

#[test]
fn append_cannot_change_the_title_or_a_time() {
    let at = || "2026-09-06T00:00:00Z".to_owned();
    refused(|next| next.title = Some("A title".into()));
    refused(|next| next.created_at = at());
    refused(|next| next.ready_at = None);
    refused(|next| next.stopped_at = Some(at()));
    refused(|next| next.deleted_at = Some(at()));
}

#[test]
fn each_retained_value_is_compared() {
    refused(|next| next.profile.revision += 1);
    refused(|next| {
        next.capabilities = RuntimeCapabilities::new([RuntimeCapability::Interrupt]);
    });
    refused(|next| {
        next.failure = Some(TypedFailure {
            class: "class".into(),
            detail: "detail".into(),
        });
    });
    refused(|next| next.requested_stop_reason = Some(AgentStopReason::Owner));
    refused(|next| next.stop_reason = Some(AgentStopReason::Owner));
    refused(|next| next.origin = AgentOrigin::WorkspaceProfile { index: 0 });
    refused(|next| next.work.attempts += 1);

    let current = agent();
    let mut install = current.clone();
    install.work.live_skills.push(AgentSkillInstallation {
        origin: Some(AgentSkillAdmissionOrigin {
            operation_id: "install-skill:1".into(),
            originating_fence: current.work.next_fence,
        }),
        ..AgentSkillInstallation::new(SkillRef {
            source: SkillSource::Ornn,
            id: SkillId::new("research"),
            version: Some("1.0".into()),
        })
    });
    assert!(is_install_admission(&current, &install));
    assert_eq!(
        retained_values(&current, &install),
        RetainedValues {
            profile: true,
            capabilities: true,
            failure: true,
            requested_stop_reason: true,
            stop_reason: true,
            origin: true,
            work: WorkChange::Install,
        }
    );
    assert!(keeps_retained_values(&current, &install));
    install.work.attempts += 1;
    assert_eq!(retained_values(&current, &install).work, WorkChange::Other);
    assert!(!keeps_retained_values(&current, &install));
}

pub(super) fn append() -> (Agent, AgentConversationMutation) {
    let mut current = agent();
    current.conversation.conversation_id = Some("conversation".into());
    current.conversation.last_seq = 2;
    let mut next = current.clone();
    next.revision += 1;
    next.conversation.last_seq = 3;
    let mutation = AgentConversationMutation {
        settings_fence: None,
        command_claim: None,
        execution_fence: None,
        trigger_execution_fence: None,
        admission_guard: None,
        expected_agent_revision: current.revision,
        expected_last_seq: 2,
        runtime_generation: 4,
        agent: next,
        appended_at: "2026-09-05T01:00:00Z".into(),
        agent_logs: vec![AgentLogKind::AgentMessage {
            content: "text".into(),
        }],
    };
    (current, mutation)
}

#[test]
fn an_append_is_checked_in_one_order() {
    use MutationCheck::{Generation, Position, Retained, Shape};
    let mut last = None;
    for check in [Position, Generation, Retained, Shape] {
        assert_eq!(mutation_step(last), MutationStep::Check(check));
        assert_eq!(mutation_step(Some((check, false))), MutationStep::Refuse);
        last = Some((check, true));
    }
    assert_eq!(mutation_step(last), MutationStep::Accept);

    assert_eq!(
        work_change(true, || unreachable!("equal work is not compared")),
        WorkChange::Same
    );
    assert_eq!(work_change(false, || true), WorkChange::Install);
    assert_eq!(work_change(false, || false), WorkChange::Other);
}

#[test]
fn an_append_is_validated_against_the_real_log() {
    let (current, mutation) = append();
    assert_eq!(validate_mutation(&current, 2, &mutation), Ok(()));
    let refused = |actual, change: &dyn Fn(&mut AgentConversationMutation)| {
        let mut changed = mutation.clone();
        change(&mut changed);
        validate_mutation(&current, actual, &changed).unwrap_err()
    };
    let conflict = SandboxStoreError::Conflict;
    assert_eq!(refused(1, &|_| ()), conflict);
    assert_eq!(refused(2, &|next| next.appended_at.clear()), conflict);
    assert_eq!(refused(2, &|next| next.runtime_generation = 0), conflict);
    assert_eq!(refused(2, &|next| next.runtime_generation = 5), conflict);
    assert_eq!(refused(2, &|next| next.agent_logs.clear()), conflict);
    assert_eq!(
        refused(2, &|next| next.agent.conversation.conversation_id = None),
        conflict
    );
    assert_eq!(
        refused(2, &|next| next.agent.status = AgentStatus::Stopped),
        conflict
    );
    assert_eq!(
        refused(2, &|next| next.agent.owner = SubjectId("other".into())),
        conflict
    );
    assert_eq!(
        refused(2, &|next| next.expected_agent_revision = u64::MAX),
        conflict
    );
    assert_eq!(
        refused(2, &|next| next.expected_last_seq = u64::MAX),
        SandboxStoreError::SequenceConflict
    );
}

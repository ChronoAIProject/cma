use super::*;
use mongodb::ClientSession;

use crate::segment_response_advance::{
    advance_result,
    rules::{capture_check, should_read, CaptureCheck},
};

pub(super) use crate::segment_response_advance::classify;

// formal: no decision — Forward the original Agent pair to the domain output-head comparison.
pub(super) fn same_output_head(before: &Agent, after: &Agent) -> bool {
    before.has_same_output_head(after)
}

// formal: no decision — Forward the original Agent pair and turn to the domain advancement check.
pub(super) fn may_have_advanced(before: &Agent, after: &Agent, turn: Option<u64>) -> bool {
    before.may_have_output_advance(after, turn)
}

// formal: core — Trace the observed change, then return the proved capture disposition. | segment_response_advance::rules::advance_disposition
pub(super) fn check(
    before: &Agent,
    after: &Agent,
    path: &'static str,
    disposition: &'static str,
    proven: bool,
    allow_advance: bool,
) -> Result<(), SandboxStoreError> {
    tracing::debug!(
        target: "cma::store::segment_response::advance",
        path,
        disposition,
        before_seq = before.conversation.last_seq,
        after_seq = after.conversation.last_seq,
        before_revision = before.revision,
        after_revision = after.revision,
        "Responses v2 output capture changed"
    );
    advance_result(proven, allow_advance)
}

// formal: blocked — The async certified log reader executes segment_response_advance::rules::should_read and returns rows for advance_proven.
pub(super) async fn legacy<P: ReadPort>(
    store: &P,
    before: &Agent,
    after: &Agent,
    head: &P::LegacyHead,
    turn: Option<u64>,
    session: &mut ClientSession,
) -> Result<SandboxStoreError, SandboxStoreError> {
    let verified_prefix = head.has_integrity_proof();
    let may_advance = verified_prefix && may_have_advanced(before, after, turn);
    if !should_read(verified_prefix, may_advance) {
        return Ok(SandboxStoreError::SequenceConflict);
    }
    let rows = store
        .read_bounded(
            &before.id,
            before.conversation.last_seq,
            head.last_seq(),
            head,
            session,
            MAX_BYTES,
        )
        .await?;
    Ok(classify(
        before,
        after,
        turn,
        rows.as_deref().unwrap_or_default(),
    ))
}

// formal: blocked — ClientSession and the async certified log reader execute segment_response_advance::rules::capture_check and advance_disposition.
pub(super) async fn check_legacy<P: ReadPort>(
    store: &P,
    before: &Agent,
    after: &Agent,
    head: &P::LegacyHead,
    turn: Option<u64>,
    session: &mut ClientSession,
    allow_advance: bool,
) -> Result<bool, SandboxStoreError> {
    match capture_check(
        head.last_seq(),
        before.conversation.last_seq,
        after.revision,
        before.revision,
        allow_advance,
    ) {
        CaptureCheck::Keep => return Ok(false),
        CaptureCheck::RequireSameHead => {
            return if same_output_head(before, after) {
                Ok(false)
            } else {
                Err(SandboxStoreError::SequenceConflict)
            };
        }
        CaptureCheck::ReadHistory => {}
    }
    let outcome = legacy(store, before, after, head, turn, session).await?;
    let proven = outcome == SandboxStoreError::CaptureAdvanced;
    check(
        before,
        after,
        "legacy_window",
        if proven { "proved" } else { "unproved" },
        proven,
        allow_advance,
    )?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::{classify, may_have_advanced, same_output_head};
    use layer2_core::{
        sandbox::{
            store::SandboxStoreError, Agent, AgentLogEntry, AgentLogKind, AgentStatus,
            AgentStopReason,
        },
        SubjectId,
    };

    const T1: &str = "2026-11-28T00:00:01Z";
    const T2: &str = "2026-11-28T00:00:02Z";

    fn fixture_resource() -> Agent {
        use layer2_core::{
            profiles::{
                AgentProfileContent, AgentProfileSnapshot, PermissionLevel, ThinkingEffort,
            },
            sandbox::{AgentOrigin, AgentWorkState, ConversationState},
            AgentId, AgentProfileId, RuntimeCapabilities, RuntimeCapability, SandboxId,
            WorkspaceId, WorktreeId,
        };

        const NOW: &str = "2026-09-05T00:00:00Z";
        Agent {
            id: AgentId("agt_advance".into()),
            worktree_id: WorktreeId("wkt_advance".into()),
            workspace_id: WorkspaceId("wks_advance".into()),
            sandbox_id: SandboxId("sbx_advance".into()),
            owner: SubjectId::new("owner-a"),
            creation_key: "manual:agt_advance".into(),
            creation_fingerprint: "d".repeat(64),
            profile: AgentProfileSnapshot {
                id: AgentProfileId("profile-agt_advance".into()),
                revision: 1,
                digest: "e".repeat(64),
                content: AgentProfileContent {
                    isolated_agent: false,
                    model: Some("model-a".into()),
                    thinking_effort: ThinkingEffort::High,
                    permission_level: PermissionLevel::Guarded,
                    skills: vec![],
                    system_prompt: String::new(),
                },
            },
            capabilities: RuntimeCapabilities::new([
                RuntimeCapability::Conversation,
                RuntimeCapability::Usage,
                RuntimeCapability::Resources,
            ]),
            status: AgentStatus::Working,
            conversation: ConversationState {
                turn_timeout: None,
                preferences: Default::default(),
                managed_guidance_revision: 0,
                observations: Default::default(),
                settings: None,
                conversation_id: None,
                runtime_generation: None,
                last_seq: 1,
                first_message: None,
                active_turn: None,
                operation: None,
                queued_messages: vec![],
            },
            work: AgentWorkState::settled(NOW.into()),
            failure: None,
            title: None,
            created_at: NOW.into(),
            updated_at: NOW.into(),
            ready_at: None,
            stopped_at: None,
            requested_stop_reason: None,
            stop_reason: None,
            deleted_at: None,
            origin: AgentOrigin::Manual,
            revision: 1,
        }
    }

    fn fixture_agent() -> Agent {
        let mut agent = fixture_resource();
        agent.profile.content.model = Some("gpt-6".into());
        agent.conversation.conversation_id = Some("conv-1".into());
        agent.conversation.runtime_generation = Some(1);
        agent.conversation.last_seq = 4;
        agent.conversation.active_turn = Some(3);
        agent.revision = 5;
        agent
    }

    fn row(agent: &Agent, seq: u64, at: &str, kind: AgentLogKind) -> AgentLogEntry {
        AgentLogEntry {
            agent_id: agent.id.clone(),
            seq,
            appended_at: at.into(),
            kind,
        }
    }

    #[test]
    fn non_output_revisions_share_head_while_drift_or_regression_conflicts() {
        let before = fixture_agent();
        assert!(same_output_head(&before, &before));

        let mut titled = before.clone();
        titled.revision += 2;
        titled.title = Some("Generated title".into());
        titled.requested_stop_reason = Some(AgentStopReason::Owner);
        titled.updated_at = T1.into();
        assert!(same_output_head(&before, &titled));

        let mut same_rev_drift = before.clone();
        same_rev_drift.title = Some("Drift".into());
        assert!(!same_output_head(&before, &same_rev_drift));
        assert!(!may_have_advanced(&before, &same_rev_drift, Some(3)));

        let mut regressed = before.clone();
        regressed.revision -= 1;
        assert!(!same_output_head(&before, &regressed));
        assert!(!may_have_advanced(&before, &regressed, Some(3)));
    }

    #[test]
    fn multi_revision_advances_classify_as_capture_advanced_and_divergence_as_conflict() {
        let before = fixture_agent();
        let rows = vec![
            row(
                &before,
                5,
                T1,
                AgentLogKind::AgentMessageDelta {
                    offset: 0,
                    content: "fast ".into(),
                },
            ),
            row(
                &before,
                6,
                T2,
                AgentLogKind::AgentMessage {
                    content: "fast answer".into(),
                },
            ),
            row(
                &before,
                7,
                T2,
                AgentLogKind::TurnCompleted { turn_sequence: 3 },
            ),
            row(
                &before,
                8,
                T2,
                AgentLogKind::StatusChanged {
                    from: AgentStatus::Working,
                    to: AgentStatus::Ready,
                },
            ),
        ];
        let mut after = before.clone();
        after.revision += 2;
        after.updated_at = T2.into();
        after.status = AgentStatus::Ready;
        after.conversation.active_turn = None;
        after.conversation.last_seq = 8;

        assert!(!same_output_head(&before, &after));
        assert!(may_have_advanced(&before, &after, Some(3)));
        assert_eq!(
            classify(&before, &after, Some(3), &rows),
            SandboxStoreError::CaptureAdvanced
        );

        let mut wrong_owner = after.clone();
        wrong_owner.owner = SubjectId::new("owner-b");
        assert!(!may_have_advanced(&before, &wrong_owner, Some(3)));
        assert_eq!(
            classify(&before, &wrong_owner, Some(3), &rows),
            SandboxStoreError::SequenceConflict
        );

        let mut wrong_active = after.clone();
        wrong_active.status = AgentStatus::Working;
        wrong_active.conversation.active_turn = Some(3);
        assert_eq!(
            classify(&before, &wrong_active, Some(3), &rows),
            SandboxStoreError::SequenceConflict
        );
    }
}

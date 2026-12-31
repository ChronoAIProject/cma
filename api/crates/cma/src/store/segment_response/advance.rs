use layer2_core::sandbox::AgentOutputCapture as _;
use super::*;
use crate::store::agent_log_reads::integrity::ReadHead;
use layer2_core::sandbox::AgentLogEntry;
use mongodb::ClientSession;

pub(super) fn same_output_head(before: &Agent, after: &Agent) -> bool {
    before.has_same_output_head(after)
}

pub(super) fn may_have_advanced(before: &Agent, after: &Agent, turn: Option<u64>) -> bool {
    before.may_have_output_advance(after, turn)
}

pub(super) fn classify(
    before: &Agent,
    after: &Agent,
    turn: Option<u64>,
    rows: &[AgentLogEntry],
) -> SandboxStoreError {
    if turn.is_some_and(|turn| before.proves_output_advance(after, turn, rows)) {
        SandboxStoreError::CaptureAdvanced
    } else {
        SandboxStoreError::SequenceConflict
    }
}

pub(super) fn check(
    before: &Agent,
    after: &Agent,
    path: &'static str,
    disposition: &'static str,
    proven: bool,
    allow_advance: bool,
) -> Result<(), SandboxStoreError> {
    tracing::debug!(
        path,
        disposition,
        before_seq = before.conversation.last_seq,
        after_seq = after.conversation.last_seq,
        before_revision = before.revision,
        after_revision = after.revision,
        "Responses v2 output capture changed"
    );
    match (proven, allow_advance) {
        (true, true) => Ok(()),
        (true, false) => Err(SandboxStoreError::CaptureAdvanced),
        (false, _) => Err(SandboxStoreError::SequenceConflict),
    }
}

pub(super) async fn legacy(
    store: &MongoSandboxStore,
    before: &Agent,
    after: &Agent,
    head: &ReadHead,
    turn: Option<u64>,
    session: &mut ClientSession,
) -> Result<SandboxStoreError, SandboxStoreError> {
    if !head.trusted || !may_have_advanced(before, after, turn) {
        return Ok(SandboxStoreError::SequenceConflict);
    }
    let rows = read_bounded(
        store,
        &before.id,
        before.conversation.last_seq,
        head.last_seq,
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

pub(super) async fn check_legacy(
    store: &MongoSandboxStore,
    before: &Agent,
    after: &Agent,
    head: &ReadHead,
    turn: Option<u64>,
    session: &mut ClientSession,
    allow_advance: bool,
) -> Result<bool, SandboxStoreError> {
    if head.last_seq == before.conversation.last_seq {
        if (after.revision == before.revision || allow_advance) && !same_output_head(before, after)
        {
            return Err(SandboxStoreError::SequenceConflict);
        }
        return Ok(false);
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

    fn fixture_agent() -> Agent {
        let mut agent = crate::auth::test_resources::agent(
            "agt_advance",
            "wkt_advance",
            "wks_advance",
            "sbx_advance",
            "owner-a",
            AgentStatus::Working,
        );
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

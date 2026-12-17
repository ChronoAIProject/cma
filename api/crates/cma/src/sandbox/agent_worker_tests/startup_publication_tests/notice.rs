use super::super::create_completion_tests::{
    admit_prompt_free_trigger, admit_trigger_first_prompt,
};
use super::*;

pub(in crate::sandbox::agent_worker_tests) async fn first_prompt_attached_before_sign_in_notice_preserves_both_logs(
) {
    use super::super::ledger_hold_tests::{scoped_receiver, ReceiverEffect};
    use layer2_core::sandbox::{AgentTitle, AgentTitleStore as _, SetAgentTitleOutcome};
    use layer3_adapter::wire::v4::OpenAgentSignInNotice;
    use std::sync::atomic::AtomicBool;

    const LATE_PROMPT: &str = "Inspect the workspace";
    const TITLE: &str = "Owner's title during startup";
    let (fixture, backend) = scoped_receiver().await;
    let h = &fixture.harness;
    let mut sandbox = h
        .store
        .get_sandbox(&h.workspace.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let revision = sandbox.revision;
    sandbox.profile.content.model_access = ModelAccess::OwnCredentials;
    sandbox.credential.sign_in = SandboxSignInState::Complete;
    sandbox.revision += 1;
    h.store.save_sandbox(revision, sandbox).await.unwrap();
    let (initial, admission) = admit_prompt_free_trigger(h).await;
    assert!(initial.work.resolved_skills.is_none());
    let lease = fixture.lease(&initial.id).await;
    let launch = super::super::startup_cases::retained_launch_for_first_prompt(
        fixture.database.client().clone(),
        fixture.database.name(),
        h,
        &initial,
        LATE_PROMPT,
    )
    .await;
    let notice = OpenAgentSignInNotice {
        url: "https://login.example.test/device".into(),
        code: None,
        message: None,
    };
    let visible = Arc::new(AtomicBool::new(false));
    let _release = backend.require_sign_in(notice, false, visible.clone());
    let candidate = fixture.candidate(&initial.id).await;
    let assert_held_open = async {
        while backend.count(ReceiverEffect::Open) == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let pinned = h.stored(&initial.id).await;
        assert_eq!(pinned.work.resolved_skills, Some(Vec::new()));
        let reused = admit_trigger_first_prompt(h, admission, &initial, launch, LATE_PROMPT).await;
        assert!(matches!(&reused, AgentAdmissionResult::Existing(_)));
        assert_eq!(reused.creation().agent.id, initial.id);
        assert_eq!(reused.creation().worktree.id, initial.worktree_id);
        let title = AgentTitle::new(TITLE).unwrap();
        assert_eq!(
            h.store
                .set_user_agent_title(&initial.id, &title, layer2_core::now_rfc3339())
                .await
                .unwrap(),
            SetAgentTitleOutcome::Set
        );
        visible.store(true, Ordering::Release);
        let logs = loop {
            let logs = h.store.agent_log(&initial.id, 0, 40).await.unwrap();
            if logs
                .iter()
                .any(|entry| matches!(entry.kind, AgentLogKind::SignInRequired { .. }))
            {
                break logs;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        let current = h.store.get_agent(&initial.id).await.unwrap().unwrap();
        assert_eq!(current.work.resolved_skills, pinned.work.resolved_skills);
        assert_eq!(current.title.as_deref(), Some(TITLE));
        assert_eq!(
            current.conversation.first_message.as_ref().unwrap().text,
            LATE_PROMPT
        );
        assert!(current.conversation.conversation_id.is_none());
        assert_eq!(current.status, AgentStatus::Starting);
        assert!(current.ready_at.is_none());
        let row = fixture.row(&initial.id).await;
        let open_key = lease
            .effect_keys(initial.id.as_str())
            .supervisor_operation_key("open_agent_complete");
        assert_eq!(
            row.get_document("startup_open_payload")
                .unwrap()
                .get_str("rt_op_id")
                .unwrap(),
            open_key.as_str()
        );
        assert!(row.get_document("startup_open_provenance").is_ok());
        let current_lease = fixture.lease(&initial.id).await;
        assert_eq!(current_lease.op_id, lease.op_id);
        assert_eq!(current_lease.originating_fence(), lease.originating_fence());
        assert_eq!(current_lease.deadline_at_ms, lease.deadline_at_ms);
        assert_eq!(backend.count(ReceiverEffect::Open), 1);
        assert!(h.backend.prompt_acceptances().is_empty());
        let command = fixture
            .database
            .collection::<mongodb::bson::Document>("agent_commands")
            .find_one(mongodb::bson::doc! {"agent_id": initial.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(command.get_str("status").unwrap(), "pending_startup");
        assert_eq!(
            logs.iter()
                .filter(|entry| matches!(entry.kind, AgentLogKind::FirstMessageChanged { .. }))
                .count(),
            1
        );
        assert_eq!(
            logs.iter()
                .filter(|entry| matches!(entry.kind, AgentLogKind::SignInRequired { .. }))
                .count(),
            1
        );
    };
    tokio::time::timeout(Duration::from_secs(15), async {
        tokio::select! {
            outcome = fixture.run(&candidate) => panic!("startup returned before sign-in publication: {outcome:?}"),
            () = assert_held_open => {},
        }
    }).await.expect("first prompt and title must survive the held Open");
    fixture.database.drop().await.unwrap();
}

//! Unit cases which intentionally inspect the service's private test boundaries.
include!("support.rs");

#[path = "visitor_allowance.rs"]
mod visitor_allowance;

#[tokio::test]
async fn machine_reuse_never_crosses_the_runtime_selected_for_the_trigger() {
    let fixture = fixture(
        ReusePolicy {
            sandbox: SandboxReusePolicy::ReuseExisting,
            workspace: WorkspaceReusePolicy::ReuseExisting,
            agent: AgentReusePolicy::ResumeExisting,
        },
        VISITOR,
        false,
        false,
        vec![],
    )
    .await;
    let mut machine = fixture.public.clone();
    machine.revision.content.target.inline = Some(
        serde_json::from_value(serde_json::json!({
            "machine_included": true,
            "agent": {"reasoning_effort":"high", "permission_mode":"guarded",
                "skills":[], "system_prompt":"", "services":[]}
        }))
        .unwrap(),
    );
    fixture.set_context(ExistingContext::LiveAgent);
    let resolve = |trigger| {
        fixture
            .service
            .resolve(&fixture.caller, trigger, &fixture.resolved_profiles, None)
    };
    let pending = resolve(&machine).await.unwrap();
    assert!(pending.resolution.sandbox.is_pending());
    assert!(!pending.existing_agent);
    {
        let mut state = fixture.contexts.state.lock().unwrap();
        let parent = state.sandbox.as_mut().unwrap();
        parent.origin = SandboxOrigin::Trigger {
            launch_id: "lnc_machine".into(),
        };
        parent.lifecycle.runtime_image_origin =
            Some(layer2_core::sandbox::SandboxRuntimeImageOrigin::ManagedMachine);
        parent.lifecycle.trigger_machine_image = Some(format!(
            "registry.example/omarchy@sha256:{}",
            "a".repeat(64)
        ));
    }
    let reused = resolve(&machine).await.unwrap();
    assert!(reused.existing_agent);
    assert!(matches!(
        reused.resolution.agent,
        ResolvedResource::Reused(_)
    ));
    assert!(resolve(&fixture.public)
        .await
        .unwrap()
        .resolution
        .sandbox
        .is_pending());
    assert!(!fixture
        .service
        .policy
        .allows_machine(&fixture.caller.subject));
}

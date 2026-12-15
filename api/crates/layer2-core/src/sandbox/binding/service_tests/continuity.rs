use super::*;

#[tokio::test]
async fn binding_conversation_checks_owner_standing_before_save_and_reuses_existing() {
    use crate::sandbox::financial_admission::{
        test_support::{restricted, ScriptedStanding},
        SpendingAction,
    };

    let f = fixture();
    let binding = f.ready().await;
    assert_ne!(binding.owner, f.caller.subject);
    let refusal = restricted();
    let standing = Arc::new(ScriptedStanding::new([Err(refusal.clone()), Ok(())]));
    f.service
        .resources
        .sandboxes
        .attach_financial_admission(standing.clone())
        .unwrap();
    let conversation_id = "synthetic-standing-conversation";
    let result = f
        .service
        .ensure_conversation_at_generation(
            &f.caller,
            &binding.binding_id,
            conversation_id,
            Some(binding.generation),
        )
        .await;
    assert!(matches!(result, Err(BindingError::Financial(error)) if error == refusal));
    assert!(f
        .store
        .binding_conversation(&binding.binding_id, binding.generation, conversation_id)
        .await
        .unwrap()
        .is_none());

    let (accepted, created) = f
        .service
        .ensure_conversation_at_generation(
            &f.caller,
            &binding.binding_id,
            conversation_id,
            Some(binding.generation),
        )
        .await
        .unwrap();
    assert!(created);
    let (replayed, created) = f
        .service
        .ensure_conversation_at_generation(
            &f.caller,
            &binding.binding_id,
            conversation_id,
            Some(binding.generation),
        )
        .await
        .unwrap();
    assert!(!created);
    assert_eq!(replayed.conversation_id, accepted.conversation_id);
    assert_eq!(replayed.revision, accepted.revision);
    standing.assert_calls(&[
        (binding.owner.clone(), SpendingAction::NewConversation),
        (binding.owner.clone(), SpendingAction::NewConversation),
    ]);
}

impl Fixture {
    pub(super) async fn finish_binding_setup(&self, binding: ProviderBinding) -> ProviderBinding {
        self.service.reconcile_binding(&binding).await.unwrap();
        let mut sandbox = self
            .store
            .get_sandbox(&binding.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        let revision = sandbox.revision;
        sandbox.status = SandboxStatus::Active;
        sandbox.work = SandboxWorkState::settled(crate::now_rfc3339());
        sandbox.credential.key_generation = 1;
        sandbox.credential.delivered = true;
        sandbox.credential.current = Some(SandboxCredentialAuthority {
            generation: 1,
            provider_key_id: format!("provided-{}", binding.key_sha256),
            provider_state_version: 1,
            issued_at: crate::now_rfc3339(),
            expires_at: String::new(),
            grant_fingerprint: content_digest(&sandbox.credential.reaches).unwrap(),
        });
        sandbox.revision += 1;
        self.store.save_sandbox(revision, sandbox).await.unwrap();
        self.service.reconcile_binding(&binding).await.unwrap();
        let binding = self
            .service
            .read(&self.caller, &binding.binding_id)
            .await
            .unwrap();
        self.service.reconcile_binding(&binding).await.unwrap();
        let mut workspace = self
            .store
            .get_workspace(&binding.workspace_id)
            .await
            .unwrap()
            .unwrap();
        let revision = workspace.revision;
        workspace.status = WorkspaceStatus::Ready;
        workspace.resolved_commit = Some("a".repeat(40));
        let ready_at = crate::now_rfc3339();
        workspace.ready_at = Some(ready_at.clone());
        workspace.work = WorkspaceWorkState::new(ready_at);
        workspace.revision += 1;
        self.store
            .save_workspace(revision, workspace)
            .await
            .unwrap();
        self.service.reconcile_binding(&binding).await.unwrap();
        let binding = self
            .service
            .read(&self.caller, &binding.binding_id)
            .await
            .unwrap();
        assert_eq!(binding.state, BindingState::Ready);
        binding
    }
}

#[tokio::test]
async fn generation_pin_prevents_conversation_allocation_before_alias_resolution() {
    let f = fixture();
    let binding = f.ready().await;
    assert!(matches!(
        f.service
            .ensure_conversation_at_generation(
                &f.caller,
                &binding.binding_id,
                "conversation_future",
                Some(binding.generation + 1)
            )
            .await,
        Err(BindingError::Conflict)
    ));
    assert!(f
        .store
        .binding_conversation(
            &binding.binding_id,
            binding.generation,
            "conversation_future"
        )
        .await
        .unwrap()
        .is_none());
    let (current, created) = f
        .service
        .ensure_conversation_at_generation(
            &f.caller,
            &binding.binding_id,
            "conversation_current",
            Some(binding.generation),
        )
        .await
        .unwrap();
    assert!(created);
    let (replayed, created) = f
        .service
        .ensure_conversation_at_generation(
            &f.caller,
            &binding.binding_id,
            "conversation_current",
            Some(binding.generation),
        )
        .await
        .unwrap();
    assert!(!created);
    assert_eq!(current, replayed);
}

#[tokio::test]
async fn unsupported_updates_and_reconciliation_retries_preserve_original_work() {
    for field in ["services", "skills", "prompt", "environment", "affinity"] {
        let f = fixture();
        let binding = f.ready().await;
        let (conversation, _) = f
            .service
            .ensure_conversation(&f.caller, "binding-one", "conversation_one")
            .await
            .unwrap();
        f.service
            .reconcile_conversation(&binding, &conversation)
            .await
            .unwrap();
        let agent = f
            .store
            .get_agent(&conversation.agent_id)
            .await
            .unwrap()
            .unwrap();
        let worktree = f
            .store
            .get_worktree(&conversation.worktree_id)
            .await
            .unwrap();
        let sandbox = f.store.get_sandbox(&binding.sandbox_id).await.unwrap();
        let workspace = f.store.get_workspace(&binding.workspace_id).await.unwrap();
        let retained = f
            .store
            .binding_conversation("binding-one", 1, "conversation_one")
            .await
            .unwrap();
        let mut changed = profile("Original instruction");
        match field {
            "services" => changed["permission"]["service_scope"] = json!(["extra-service"]),
            "skills" => {
                changed["context"]["skills"] =
                    json!([{ "source":"ornn", "id":"new-skill", "version":"1.0" }])
            }
            "prompt" => changed["context"]["system_prompt"] = json!("Revised instruction"),
            "affinity" => changed["environment"]["session_affinity"] = json!("source_user"),
            _ => changed["environment"]["size"]["cpu_cores"] = json!(2),
        }
        let digest = format!("sha256:{}", content_digest(&changed).unwrap());
        for _ in 0..3 {
            assert!(
                matches!(
                    f.service
                        .put(&f.caller, "binding-one", changed.clone(), &digest, &f.key)
                        .await,
                    Err(BindingError::ReconfigurationUnsupported)
                ),
                "{field}"
            );
            let observed = f.binding().await;
            assert_eq!(observed, binding);
            f.service.reconcile_binding(&observed).await.unwrap();
            f.service
                .reconcile_conversation(&observed, retained.as_ref().unwrap())
                .await
                .unwrap();
            assert_eq!(
                f.store.get_agent(&conversation.agent_id).await.unwrap(),
                Some(agent.clone())
            );
            assert_eq!(
                f.store
                    .get_worktree(&conversation.worktree_id)
                    .await
                    .unwrap(),
                worktree
            );
            assert_eq!(
                f.store.get_sandbox(&binding.sandbox_id).await.unwrap(),
                sandbox
            );
            assert_eq!(
                f.store.get_workspace(&binding.workspace_id).await.unwrap(),
                workspace
            );
            assert_eq!(
                f.store
                    .binding_conversation("binding-one", 1, "conversation_one")
                    .await
                    .unwrap(),
                retained
            );
            assert!(f.binding().await.previous.is_none());
        }
        // An unchanged retry remains supported after the refused update.
        assert_eq!(f.put("binding-one", "Original instruction").await, binding);
        let (replayed, created) = f
            .service
            .ensure_conversation(&f.caller, "binding-one", "conversation_one")
            .await
            .unwrap();
        assert!(!created);
        assert_eq!(replayed.agent_id, agent.id);
        assert_eq!(replayed.worktree_id, agent.worktree_id);
    }
}

#[tokio::test]
async fn metadata_update_keeps_the_existing_conversation_and_can_be_replayed() {
    let f = fixture();
    let original = f.ready().await;
    let (conversation, _) = f
        .service
        .ensure_conversation(&f.caller, "binding-one", "conversation_one")
        .await
        .unwrap();
    f.service
        .reconcile_conversation(&original, &conversation)
        .await
        .unwrap();
    let agent = f.store.get_agent(&conversation.agent_id).await.unwrap();
    let mut value = profile("Original instruction");
    value["metadata"]["name"] = json!("Renamed binding");
    let digest = format!("sha256:{}", content_digest(&value).unwrap());
    let next = f
        .service
        .put(&f.caller, "binding-one", value.clone(), &digest, &f.key)
        .await
        .unwrap();
    assert_eq!(next.generation, original.generation);
    assert_eq!(next.sandbox_id, original.sandbox_id);
    assert_eq!(next.workspace_id, original.workspace_id);
    assert_eq!(next.work, BindingWork::Idle);
    assert!(next.previous.is_none());
    f.service.reconcile_binding(&next).await.unwrap();
    f.service
        .reconcile_conversation(&next, &conversation)
        .await
        .unwrap();
    assert_eq!(
        f.store.get_agent(&conversation.agent_id).await.unwrap(),
        agent
    );
    assert_eq!(
        f.service
            .put(&f.caller, "binding-one", value, &digest, &f.key)
            .await
            .unwrap(),
        next
    );
}

#[tokio::test]
async fn rejected_profile_edit_keeps_old_binding_and_new_binding_uses_published_profile() {
    let f = fixture();
    let mut original = profile("Prompt v1");
    original["context"]["skills"] =
        json!([{"source":"ornn","id":"fixture-skill","version":"1.0.0"}]);
    let first = f.ready_with_profile(original.clone(), None).await;
    let (old, created) = f
        .service
        .ensure_conversation(&f.caller, &first.binding_id, "partition_a")
        .await
        .unwrap();
    assert!(created);
    f.service
        .reconcile_conversation(&first, &old)
        .await
        .unwrap();
    let old_agent = f.store.get_agent(&old.agent_id).await.unwrap().unwrap();

    let mut proposed = original;
    proposed["context"]["skills"][0]["version"] = "2.0.0".into();
    let skill_digest = format!("sha256:{}", content_digest(&proposed).unwrap());
    assert!(matches!(
        f.service
            .put(&f.caller, &first.binding_id, proposed.clone(), &skill_digest, &f.key)
            .await,
        Err(BindingError::SkillVersionUpdateUnsupported { installed, requested, .. })
            if installed == "1.0.0" && requested == "2.0.0"
    ));

    proposed["context"]["system_prompt"] = "Prompt v2".into();
    let digest = format!("sha256:{}", content_digest(&proposed).unwrap());
    assert_ne!(digest, first.profile_digest);
    assert!(matches!(
        f.service
            .put(
                &f.caller,
                &first.binding_id,
                proposed.clone(),
                &digest,
                &f.key
            )
            .await,
        Err(BindingError::ReconfigurationUnsupported)
    ));
    let retained = f.binding().await;
    assert_eq!(retained, first);
    assert_eq!(retained.profile.agent.system_prompt, "Prompt v1");
    assert_eq!(
        retained.profile.agent.skills[0].version.as_deref(),
        Some("1.0.0")
    );

    let (new, created) = f
        .service
        .ensure_conversation(&f.caller, &retained.binding_id, "partition_b")
        .await
        .unwrap();
    assert!(created);
    assert_ne!(new.agent_id, old.agent_id);
    f.service
        .reconcile_conversation(&retained, &new)
        .await
        .unwrap();
    let agent = f.store.get_agent(&new.agent_id).await.unwrap().unwrap();
    assert_eq!(agent.profile.content, retained.profile.agent);
    assert_eq!(agent.profile.content.system_prompt, "Prompt v1");
    assert_eq!(
        agent.profile.content.skills[0].version.as_deref(),
        Some("1.0.0")
    );
    assert_eq!(
        f.store.get_agent(&old.agent_id).await.unwrap().unwrap(),
        old_agent
    );
    let new_key =
        ProvidedCredential::new(format!("nyx_{}", uuid::Uuid::new_v4().simple())).unwrap();
    let revision_binding = f
        .service
        .put(&f.caller, "binding-revised", proposed, &digest, &new_key)
        .await
        .unwrap();
    let revision_binding = f.finish_binding_setup(revision_binding).await;
    assert_eq!(revision_binding.profile_digest, digest);
    assert_ne!(revision_binding.binding_id, retained.binding_id);

    let (fresh, created) = f
        .service
        .ensure_conversation(&f.caller, &revision_binding.binding_id, "partition_c")
        .await
        .unwrap();
    assert!(created);
    assert_ne!(fresh.agent_id, old.agent_id);
    f.service
        .reconcile_conversation(&revision_binding, &fresh)
        .await
        .unwrap();
    let fresh_agent = f.store.get_agent(&fresh.agent_id).await.unwrap().unwrap();
    assert_eq!(fresh_agent.profile.content, revision_binding.profile.agent);
    assert_eq!(fresh_agent.profile.content.system_prompt, "Prompt v2");
    assert_eq!(
        fresh_agent.profile.content.skills[0].version.as_deref(),
        Some("2.0.0")
    );
    assert_eq!(
        f.store.get_agent(&old.agent_id).await.unwrap().unwrap(),
        old_agent
    );
}

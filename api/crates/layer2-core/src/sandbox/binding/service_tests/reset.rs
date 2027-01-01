use super::{resource_access::ready_conversation, *};
pub(super) use crate::sandbox::command_test_support::binding_fixture::delete;
use crate::sandbox::command_test_support::binding_fixture::{ready_successor, reset_request};

#[tokio::test]
async fn reset_is_lazy_idempotent_and_preserves_healthy_partition_and_history() {
    for kind in ["human", "organization"] {
        let f = fixture();
        let mut profile = profile("reset");
        profile["metadata"]["owner"]["kind"] = kind.into();
        let binding = f.ready_with_profile(profile, None).await;
        let old = ready_conversation(&f, &binding).await;
        let (healthy, _) = f
            .service
            .ensure_conversation(&f.caller, &binding.binding_id, "healthy-partition")
            .await
            .unwrap();
        delete(&f, &old).await;
        let reset = reset_request(&binding, &old, "one");
        assert!(matches!(
            f.service
                .reset_conversation(&f.caller, reset.clone(), false)
                .await,
            Err(BindingError::ResetRefused("partition_reset_disabled"))
        ));
        let (a, b) = tokio::join!(
            f.service.reset_conversation(&f.caller, reset.clone(), true),
            f.service.reset_conversation(&f.caller, reset.clone(), true)
        );
        let receipt = a.unwrap();
        assert_eq!(receipt, b.unwrap());
        assert_eq!(receipt.head.incarnation, 1);
        assert_eq!(
            f.service
                .reset_conversation(&f.caller, reset.clone(), false)
                .await
                .unwrap(),
            receipt
        );
        assert!(f
            .store
            .get_agent(&receipt.head.successor.agent_id)
            .await
            .unwrap()
            .is_none());
        f.service.reconcile(100).await.unwrap();
        assert!(f
            .store
            .get_agent(&receipt.head.successor.agent_id)
            .await
            .unwrap()
            .is_none());
        let inspected = f
            .service
            .inspect_conversation(&f.caller, &binding.binding_id, "scoped-conversation")
            .await
            .unwrap();
        assert_eq!(inspected.incarnation, 1);
        assert_eq!(inspected.conversation, receipt.head.successor);
        assert_eq!(inspected.transport_conversation_id, "scoped-conversation");
        let (a, b) = tokio::join!(
            f.service
                .ensure_conversation(&f.caller, &binding.binding_id, "scoped-conversation"),
            f.service
                .ensure_conversation(&f.caller, &binding.binding_id, "scoped-conversation")
        );
        let (a, ac) = a.unwrap();
        let (b, bc) = b.unwrap();
        assert_eq!(a, b);
        assert_ne!(ac, bc);
        let successor = ready_successor(&f, &a).await;
        assert_ne!(successor.agent_id, old.agent_id);
        assert_eq!(
            f.service
                .ensure_conversation(&f.caller, &binding.binding_id, "healthy-partition")
                .await
                .unwrap()
                .0,
            healthy
        );
        assert_eq!(
            f.store
                .binding_conversation(
                    &binding.binding_id,
                    binding.generation,
                    &old.conversation_id
                )
                .await
                .unwrap(),
            Some(old.clone())
        );
        let access = BindingAccessService::new(f.store.clone());
        let principal = access.authenticate(&f.key.sha256()).await.unwrap().unwrap();
        assert_eq!(
            access
                .resolve(&principal, "scoped-conversation")
                .await
                .unwrap()
                .conversation,
            successor
        );
        assert_eq!(
            access
                .resolve(&principal, old.agent_id.as_str())
                .await
                .unwrap()
                .conversation,
            old
        );
        let mut changed = reset.clone();
        changed.request_digest = "f".repeat(64);
        assert!(matches!(
            f.service.reset_conversation(&f.caller, changed, true).await,
            Err(BindingError::ResetRefused("partition_reset_key_conflict"))
        ));
        let stale = reset_request(&binding, &old, "another");
        assert!(matches!(
            f.service.reset_conversation(&f.caller, stale, true).await,
            Err(BindingError::ResetRefused(
                "partition_reset_mapping_changed"
            ))
        ));
        delete(&f, &successor).await;
        let second = f
            .service
            .reset_conversation(&f.caller, reset_request(&binding, &successor, "two"), true)
            .await
            .unwrap();
        assert_eq!(second.head.incarnation, 2);
        assert_ne!(second.head.successor.agent_id, successor.agent_id);
        f.service
            .retire_conversation(&f.caller, &binding.binding_id, "scoped-conversation")
            .await
            .unwrap();
        let retired = f
            .service
            .inspect_conversation(&f.caller, &binding.binding_id, "scoped-conversation")
            .await
            .unwrap();
        assert_eq!(
            retired.conversation.agent_id,
            second.head.successor.agent_id
        );
        assert_eq!(
            retired.conversation.state,
            BindingConversationState::Retiring
        );
        assert!(f
            .service
            .ensure_conversation(&f.caller, &binding.binding_id, "scoped-conversation")
            .await
            .is_err());
        assert_eq!(
            f.service
                .reset_conversation(&f.caller, reset, true)
                .await
                .unwrap(),
            receipt
        );
    }
}

#[tokio::test]
async fn reset_requires_exact_owner_manager_and_terminal_settled_agent() {
    let f = fixture();
    let binding = f.ready().await;
    let old = ready_conversation(&f, &binding).await;
    let reset = reset_request(&binding, &old, "one");
    assert!(matches!(
        f.service
            .reset_conversation(&f.caller, reset.clone(), true)
            .await,
        Err(BindingError::ResetRefused(
            "partition_reset_agent_not_deleted"
        ))
    ));
    let mut foreign = reset.clone();
    foreign.owner = crate::resource_access::ResourceOwner::Organization {
        subject: binding.owner.clone(),
    };
    assert!(matches!(
        f.service.reset_conversation(&f.caller, foreign, true).await,
        Err(BindingError::NotFound)
    ));
    let stranger = Caller::new(SubjectId::new("stranger"), f.caller.authorization.clone());
    assert!(matches!(
        f.service
            .reset_conversation(&stranger, reset.clone(), true)
            .await,
        Err(BindingError::NotFound)
    ));
    let before = f.binding().await;
    let state = f
        .store
        .conversation_reset_state(&binding.binding_id)
        .await
        .unwrap();
    for authorization in [
        Authorization::none(),
        Authorization::new([Capability::ManageGatewayRecords]),
        Authorization::new([Capability::ManageProviderBindings]),
    ] {
        let forbidden = Caller::new(f.caller.subject.clone(), authorization);
        assert!(matches!(
            f.service
                .reset_conversation(&forbidden, reset.clone(), true)
                .await,
            Err(BindingError::Forbidden)
        ));
        assert_eq!(f.binding().await, before);
        assert_eq!(
            f.store
                .conversation_reset_state(&binding.binding_id)
                .await
                .unwrap(),
            state
        );
    }
    delete(&f, &old).await;
    let mut sandbox = f
        .store
        .get_sandbox(&binding.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let revision = sandbox.revision;
    sandbox.status = SandboxStatus::Failed;
    sandbox.revision += 1;
    f.store.save_sandbox(revision, sandbox).await.unwrap();
    assert!(matches!(
        f.service.reset_conversation(&f.caller, reset, true).await,
        Err(BindingError::ResetRefused(
            "partition_reset_parents_unavailable"
        ))
    ));
}

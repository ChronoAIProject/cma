use super::*;

#[path = "../../../layer2-core/src/sandbox/agent_reads_tests/resource_access_tests/service_tests/reads/response_observation_fixture.rs"]
mod snapshots;

#[tokio::test(start_paused = true)]
async fn paired_interruption_rechecks_both_permissions_on_one_committed_snapshot() {
    for revoke in [true, false] {
        let (store, _, authority, target) = fixture().await;
        let entered = Arc::new(Notify::new());
        let resume = Arc::new(Notify::new());
        let counted = Arc::new(snapshots::CountedAccess {
            inner: store.clone(),
            calls: AtomicUsize::new(0),
            gate: Some((entered.clone(), resume.clone())),
            delays: Mutex::new(vec![Duration::from_millis(100); 4]),
        });
        let access = Arc::new(ResourceAccessService::new(
            counted.clone(),
            authority.clone(),
        ));
        let service = AgentCommandService::new(store.clone(), access, authority);
        let caller = context("owner");
        let submission = InterruptingMessageSubmission {
            agent_id: target.agent_id,
            target: target.target,
            expected_agent_revision: target.expected_agent_revision,
            text: "Replacement".into(),
            idempotency_key: "paired-committed-snapshot".into(),
        };
        let submit = || {
            Box::pin(service.interrupt_with_message(
                &caller,
                "selected-credential",
                CommandSubmissionSource::Api,
                submission.clone(),
            ))
        };
        let started = tokio::time::Instant::now();
        let mut pending = submit();
        tokio::select! {
            result = &mut pending => panic!("returned before the closing fence: {result:?}"),
            arrived = tokio::time::timeout(Duration::from_secs(2), entered.notified()) =>
                arrived.expect("committed pair needs a closing fence"),
        }
        let page = PageRequest::default();
        let commands = || store.command_work_page(&page);
        assert_eq!(commands().await.unwrap().items.len(), 3);
        if revoke {
            share(&store, None).await;
        }
        resume.notify_one();
        let result = pending.await;
        if revoke {
            assert!(
                matches!(
                    result,
                    Err(TargetedControlError::Admission(
                        CommandAdmissionError::Access(ResourceAccessError::Store(
                            ResourceAccessStoreError::Conflict
                        ))
                    ))
                ),
                "{result:?}"
            );
        } else {
            let accepted = result.unwrap();
            assert_eq!(counted.calls.load(Ordering::SeqCst), 3);
            assert!(started.elapsed() < Duration::from_millis(400));
            assert_eq!(submit().await.unwrap(), accepted);
        }
        assert_eq!(commands().await.unwrap().items.len(), 3);
    }
}

#[tokio::test]
async fn paired_interruption_verifies_one_current_custody_per_request() {
    let (store, service, authority, target) = fixture().await;
    let submission = InterruptingMessageSubmission {
        agent_id: target.agent_id,
        target: target.target,
        expected_agent_revision: target.expected_agent_revision,
        text: "Replacement".into(),
        idempotency_key: "one-paired-custody".into(),
    };
    let caller = context("owner");
    let submit = || {
        service.interrupt_with_message(
            &caller,
            "selected-credential",
            CommandSubmissionSource::Api,
            submission.clone(),
        )
    };
    let before = authority.calls.load(Ordering::SeqCst);
    let first = Box::pin(submit()).await.unwrap();
    assert_eq!(
        authority.calls.load(Ordering::SeqCst) - before,
        1,
        "one custody verification for an atomic pair"
    );
    assert_eq!(Box::pin(submit()).await.unwrap(), first);
    assert_eq!(authority.calls.load(Ordering::SeqCst) - before, 2);
    *authority.answer.lock().unwrap() = Err(CommandAuthorizationError::Revoked);
    assert!(matches!(
        Box::pin(submit()).await,
        Err(TargetedControlError::Admission(
            CommandAdmissionError::Authority(CommandAuthorizationError::Revoked)
        ))
    ));
    assert_eq!(authority.calls.load(Ordering::SeqCst) - before, 3);
    assert_eq!(
        store
            .command_work_page(&PageRequest::default())
            .await
            .unwrap()
            .items
            .len(),
        3
    );
}

#[tokio::test]
async fn response_control_rejects_standing_for_another_subject_or_source() {
    use layer2_core::account_deletion::{AccountDeletionError, AccountStanding, AvailableAccounts};
    struct FrozenOwner;
    #[async_trait]
    impl AccountStanding for FrozenOwner {
        async fn erasing(&self, subject: &SubjectId) -> Result<bool, AccountDeletionError> {
            Ok(subject == &SubjectId::new("owner"))
        }
    }
    let (store, _, authority, target) = fixture().await;
    let standing: Arc<dyn AccountStanding> = Arc::new(FrozenOwner);
    let access = ResourceAccessService::new(store.clone(), authority.clone())
        .with_account_standing(standing.clone());
    let service = AgentCommandService::new(store.clone(), Arc::new(access), authority.clone());
    let caller = context("owner");
    let before = authority.calls.load(Ordering::SeqCst);
    for (source, subject) in [
        (standing.clone(), SubjectId::new("other")),
        (
            Arc::new(AvailableAccounts) as Arc<dyn AccountStanding>,
            SubjectId::new("owner"),
        ),
    ] {
        let (result, opening) = ResourceAccessService::scope_deferred_opening_standing(
            source,
            subject,
            Arc::default(),
            None,
            Box::pin(service.admit_response_control(
                &caller,
                "selected-credential",
                CommandSubmissionSource::Api,
                target.clone(),
            )),
        )
        .await;
        assert!(opening.unwrap().is_some());
        assert!(matches!(
            result,
            Err(TargetedControlError::Admission(
                CommandAdmissionError::Access(ResourceAccessError::AccountDeletionInProgress)
            ))
        ));
    }
    assert_eq!(authority.calls.load(Ordering::SeqCst), before);
    assert_eq!(
        store
            .command_work_page(&PageRequest::default())
            .await
            .unwrap()
            .items
            .len(),
        1
    );
}

#[tokio::test]
async fn paired_interruption_checks_standing_once_per_opening_and_once_on_release() {
    struct Standing(AtomicUsize);
    #[async_trait]
    impl layer2_core::account_deletion::AccountStanding for Standing {
        async fn erasing(
            &self,
            subject: &SubjectId,
        ) -> Result<bool, layer2_core::account_deletion::AccountDeletionError> {
            assert_eq!(subject, &SubjectId::new("owner"));
            // Freeze at the first closing fence, after the pair committed.
            Ok(self.0.fetch_add(1, Ordering::SeqCst) == 2)
        }
    }
    let (store, _, authority, target) = fixture().await;
    let standing = Arc::new(Standing(AtomicUsize::new(0)));
    let access = ResourceAccessService::new(store.clone(), authority.clone())
        .with_account_standing(standing.clone());
    let service = AgentCommandService::new(store.clone(), Arc::new(access), authority);
    let caller = context("owner");
    let submit = || {
        Box::pin(service.interrupt_with_message(
            &caller,
            "selected-credential",
            CommandSubmissionSource::Api,
            InterruptingMessageSubmission {
                agent_id: target.agent_id.clone(),
                target: target.target.clone(),
                expected_agent_revision: target.expected_agent_revision,
                text: "Replacement".into(),
                idempotency_key: "closing-standing".into(),
            },
        ))
    };
    assert!(matches!(
        submit().await,
        Err(TargetedControlError::Admission(
            CommandAdmissionError::Access(ResourceAccessError::AccountDeletionInProgress)
        ))
    ));
    assert_eq!(standing.0.load(Ordering::SeqCst), 3);
    let original = submit().await.unwrap();
    assert_eq!(standing.0.load(Ordering::SeqCst), 6);
    assert_eq!(submit().await.unwrap(), original);
    assert_eq!(standing.0.load(Ordering::SeqCst), 9);
    assert_eq!(
        store
            .command_work_page(&PageRequest::default())
            .await
            .unwrap()
            .items
            .len(),
        3
    );
}

#[tokio::test]
async fn paired_interruption_rejects_a_closed_second_policy_and_an_expired_credential() {
    struct CloseSecondOpening(AtomicUsize);
    #[async_trait]
    impl layer2_core::account_deletion::AccountStanding for CloseSecondOpening {
        async fn erasing(
            &self,
            _: &SubjectId,
        ) -> Result<bool, layer2_core::account_deletion::AccountDeletionError> {
            Ok(self.0.fetch_add(1, Ordering::SeqCst) == 1)
        }
    }

    let (store, service, authority, target) = fixture().await;
    let submission = InterruptingMessageSubmission {
        agent_id: target.agent_id,
        target: target.target,
        expected_agent_revision: target.expected_agent_revision,
        text: "Replacement".into(),
        idempotency_key: "paired-expiry".into(),
    };
    let opening = Arc::new(CloseSecondOpening(AtomicUsize::new(0)));
    let access = ResourceAccessService::new(store.clone(), authority.clone())
        .with_account_standing(opening.clone());
    let guarded = AgentCommandService::new(store.clone(), Arc::new(access), authority.clone());
    let caller = context("owner");
    let before = authority.calls.load(Ordering::SeqCst);
    let result = Box::pin(guarded.interrupt_with_message(
        &caller,
        "selected-credential",
        CommandSubmissionSource::Api,
        submission.clone(),
    ))
    .await;
    assert!(
        matches!(
            result,
            Err(TargetedControlError::Admission(
                CommandAdmissionError::Access(ResourceAccessError::AccountDeletionInProgress)
            ))
        ),
        "{result:?}"
    );
    assert_eq!(opening.0.load(Ordering::SeqCst), 2);
    assert_eq!(authority.calls.load(Ordering::SeqCst), before);
    let mut expired = caller;
    expired.credential_source = CredentialSource::Independent {
        expires_at: Some(SystemTime::UNIX_EPOCH),
    };
    let result = Box::pin(service.interrupt_with_message(
        &expired,
        "selected-credential",
        CommandSubmissionSource::Api,
        submission,
    ))
    .await;
    assert!(result.is_err(), "{result:?}");
    assert_eq!(
        store
            .command_work_page(&PageRequest::default())
            .await
            .unwrap()
            .items
            .len(),
        1
    );
}

// Pause between the two policy openings. The second race point is the
// shared custody call, after both openings and before the atomic reservation.
struct SecondOpening {
    calls: AtomicUsize,
    entered: Arc<Notify>,
    release: Arc<Notify>,
}

#[async_trait]
impl layer2_core::account_deletion::AccountStanding for SecondOpening {
    async fn erasing(
        &self,
        _: &SubjectId,
    ) -> Result<bool, layer2_core::account_deletion::AccountDeletionError> {
        if self.calls.fetch_add(1, Ordering::SeqCst) == 1 {
            self.entered.notify_one();
            self.release.notified().await;
        }
        Ok(false)
    }
}

#[tokio::test]
async fn interruption_recovers_the_exact_pair_or_proves_refusal_after_authorization_races() {
    for accepted in [false, true] {
        for advance_at in [1, 2] {
            let (store, service, authority, target) = fixture().await;
            let submission = InterruptingMessageSubmission {
                agent_id: target.agent_id.clone(),
                target: target.target,
                expected_agent_revision: target.expected_agent_revision,
                text: "Replacement".into(),
                idempotency_key: "paired-interruption".into(),
            };
            let caller = context("owner");
            let submit = |service: Arc<AgentCommandService>| {
                let submission = submission.clone();
                let caller = &caller;
                Box::pin(async move {
                    service
                        .interrupt_with_message(
                            caller,
                            "selected-credential",
                            CommandSubmissionSource::Api,
                            submission,
                        )
                        .await
                })
            };
            let original = if accepted {
                Some(submit(service).await.unwrap())
            } else {
                None
            };
            let entered = Arc::new(Notify::new());
            let release = Arc::new(Notify::new());
            let access = Arc::new(
                ResourceAccessService::new(store.clone(), authority).with_account_standing(
                    Arc::new(SecondOpening {
                        calls: AtomicUsize::new(0),
                        entered: entered.clone(),
                        release: release.clone(),
                    }),
                ),
            );
            let gated = Arc::new(Authority {
                gate: Some((entered.clone(), release.clone())),
                ..Authority::new()
            });
            let mut pending = submit(AgentCommandService::new(store.clone(), access, gated));
            let mut calls = 0;
            let result = loop {
                tokio::select! {
                    result = &mut pending => break result,
                    _ = entered.notified() => {
                        calls += 1;
                        assert!(calls <= 4);
                        if calls == advance_at {
                            let mut agent = store.get_agent(&target.agent_id).await.unwrap().unwrap();
                            let previous = agent.revision;
                            agent.revision += 1;
                            store.save_agent(previous, agent).await.unwrap();
                        }
                        release.notify_one();
                    }
                }
            };
            assert!(calls >= advance_at);
            if let Some(original) = original {
                assert_eq!(result.unwrap(), original);
            } else {
                assert!(
                    matches!(result, Err(TargetedControlError::NotAdmitted)),
                    "{result:?}"
                );
            }
            assert_eq!(
                store
                    .command_work_page(&PageRequest::default())
                    .await
                    .unwrap()
                    .items
                    .len(),
                if accepted { 3 } else { 1 }
            );
        }
    }
}

#[tokio::test]
async fn paired_interruption_replays_both_receipts_after_interrupt_support_is_lost() {
    let (store, service, _, target) = fixture().await;
    let caller = context("owner");
    let mut pair = InterruptingMessageSubmission {
        agent_id: target.agent_id,
        target: target.target,
        expected_agent_revision: target.expected_agent_revision,
        text: "Replacement".into(),
        idempotency_key: "retained-pair".into(),
    };
    let submit = |pair| {
        Box::pin(service.interrupt_with_message(
            &caller,
            "selected-credential",
            CommandSubmissionSource::Api,
            pair,
        ))
    };
    let accepted = submit(pair.clone()).await.unwrap();
    let mut agent = store.get_agent(&pair.agent_id).await.unwrap().unwrap();
    let previous = agent.revision;
    agent.capabilities = RuntimeCapabilities::new([RuntimeCapability::Conversation]);
    agent.revision += 1;
    let current = agent.revision;
    store.save_agent(previous, agent).await.unwrap();

    assert_eq!(submit(pair.clone()).await.unwrap(), accepted);
    pair.idempotency_key = "fresh-pair".into();
    pair.expected_agent_revision = current;
    assert!(matches!(
        submit(pair).await,
        Err(TargetedControlError::CapabilityUnsupported)
    ));
    assert_eq!(
        store
            .command_work_page(&PageRequest::default())
            .await
            .unwrap()
            .items
            .len(),
        3,
        "only the original response and the accepted pair exist"
    );
}

#[tokio::test]
async fn public_control_capability_refusal_is_distinct_and_replay_precedes_it() {
    let (store, service, _, mut request) = fixture().await;
    let accepted = service
        .admit_response_control(
            &context("owner"),
            "selected-credential",
            CommandSubmissionSource::Api,
            request.clone(),
        )
        .await
        .unwrap();
    let mut agent = store.get_agent(&request.agent_id).await.unwrap().unwrap();
    let previous = agent.revision;
    agent.capabilities = RuntimeCapabilities::new([RuntimeCapability::Conversation]);
    agent.revision += 1;
    store.save_agent(previous, agent.clone()).await.unwrap();
    assert_eq!(
        service
            .admit_response_control(
                &context("owner"),
                "selected-credential",
                CommandSubmissionSource::Api,
                request.clone()
            )
            .await
            .unwrap(),
        accepted
    );
    request.idempotency_key = "new-unsupported".into();
    request.expected_agent_revision = agent.revision;
    assert!(matches!(
        service
            .admit_response_control(
                &context("owner"),
                "selected-credential",
                CommandSubmissionSource::Api,
                request.clone()
            )
            .await,
        Err(TargetedControlError::CapabilityUnsupported)
    ));
    request.target.turn_sequence += 1;
    assert!(matches!(
        service
            .admit_response_control(
                &context("owner"),
                "selected-credential",
                CommandSubmissionSource::Api,
                request
            )
            .await,
        Err(TargetedControlError::Admission(
            CommandAdmissionError::Ledger(CommandLedgerError::NotAdmissible)
        ))
    ));
}

#[tokio::test]
async fn control_observation_is_safe_current_history_and_not_operation_authority() {
    let (store, service, authority, request) = fixture().await;
    share(&store, None).await;
    let observed = service
        .observe_response_controls(
            &context("reader"),
            Some("selected-credential"),
            &request.agent_id,
            &request.target.response_id,
        )
        .await
        .unwrap();
    assert_eq!(observed.target.as_ref(), Some(&request.target));
    assert!(observed.target_active && observed.runtime_support.cancel);
    assert!(service
        .admit_response_control(
            &context("reader"),
            "selected-credential",
            CommandSubmissionSource::Api,
            request.clone()
        )
        .await
        .is_err());
    // This fixture authority grants its configured role to every queried
    // subject. Revoke that membership before asserting a nonmember read fails.
    *authority.membership.lock().unwrap() = Err(MembershipError::NotMember);
    for (caller, agent) in [
        (context("unrelated"), request.agent_id.clone()),
        (context("owner"), AgentId("wrong-agent".into())),
    ] {
        assert!(service
            .observe_response_controls(
                &caller,
                Some("selected-credential"),
                &agent,
                &request.target.response_id
            )
            .await
            .is_err());
    }
    let mut agent = store.get_agent(&request.agent_id).await.unwrap().unwrap();
    let previous = agent.revision;
    agent.created_at = "2099-09-05T00:00:00Z".into();
    agent.revision += 1;
    store.save_agent(previous, agent).await.unwrap();
    assert!(matches!(
        service
            .observe_response_controls(
                &context("owner"),
                Some("selected-credential"),
                &request.agent_id,
                &request.target.response_id
            )
            .await,
        Err(CommandAdmissionError::Ledger(CommandLedgerError::NotFound))
    ));
}

#[tokio::test]
async fn interrupt_readiness_is_scoped_to_the_selected_command_before_claim() {
    let (store, service, authority, target) = fixture().await;
    let caller = context("owner");
    let accepted = service
        .interrupt_with_message(
            &caller,
            "selected-credential",
            CommandSubmissionSource::Api,
            InterruptingMessageSubmission {
                agent_id: target.agent_id.clone(),
                target: target.target.clone(),
                expected_agent_revision: target.expected_agent_revision,
                text: "replacement".into(),
                idempotency_key: "readiness".into(),
            },
        )
        .await
        .unwrap();
    let control = store
        .get_command(&accepted.control.receipt.command_id)
        .await
        .unwrap()
        .unwrap();
    let replacement = store
        .get_command(&accepted.response.receipt.command_id)
        .await
        .unwrap()
        .unwrap();
    let access = ResourceAccessService::new(store.clone(), authority);
    let proof = access
        .authorize_personal_command_execution(&caller.caller, &control.receipt.envelope)
        .await
        .unwrap();
    let (agent, parent) = proof
        .interrupt_readiness_target(&control.receipt.envelope)
        .expect("the issued authorization already observed the selected Agent");
    assert_eq!(agent.id, target.agent_id);
    assert_eq!(
        agent.conversation.active_turn,
        Some(target.target.turn_sequence)
    );
    assert_eq!(agent.sandbox_id, parent.id);
    let mut other = control.receipt.envelope.clone();
    other.command_id = layer2_core::ids::AgentCommandId::generate();
    assert!(proof.interrupt_readiness_target(&other).is_none());
    assert!(access
        .authorize_personal_command_execution(&caller.caller, &replacement.receipt.envelope)
        .await
        .unwrap()
        .interrupt_readiness_target(&replacement.receipt.envelope)
        .is_none());

    share(&store, None).await;
    assert!(proof.current_snapshot().await.is_err());
}

use layer2_core::account_deletion::{AccountDeletionError, AccountStanding};
struct DeniedStanding;

#[async_trait::async_trait]
impl AccountStanding for DeniedStanding {
    async fn erasing(&self, _: &SubjectId) -> Result<bool, AccountDeletionError> {
        Ok(true)
    }
}

#[tokio::test]
async fn deferred_denial_precedes_missing_binding_and_claim_is_one_use() {
    use layer2_core::resource_access::{
        AccessPurpose, CredentialContext, CredentialSource, ResourceAccessStoreError,
        ResourceActor, ResourceCapability, ResourceTarget,
    };
    use layer2_core::Capability;
    use std::sync::OnceLock;
    let (store, _, organizations, _) = fixture().await;
    let subject = SubjectId::new("owner");
    let context = CallerContext {
        credential_source: CredentialSource::Binding,
        caller: Caller::new(
            subject.clone(),
            Authorization::new([Capability::UseBindingConversations]),
        ),
        credential: CredentialContext {
            issuer: "binding:local".into(),
            credential_id: "credential".into(),
            subject: subject.clone(),
        },
        actor: ResourceActor::Api {
            subject: subject.clone(),
            delegation_id: None,
        },
        memberships: vec![],
    };
    let service = ResourceAccessService::new(store, organizations);
    let target = ResourceTarget::Agent {
        agent_id: layer2_core::AgentId("agt_example".into()),
    };
    let published = Arc::new(OnceLock::new());
    let ((), standing) = ResourceAccessService::scope_deferred_opening_standing(
        Arc::new(DeniedStanding),
        subject.clone(),
        published.clone(),
        None,
        async {
            assert!(matches!(
                service
                    .authorize_for_purpose_with_opening_standing(
                        &context,
                        None,
                        &target,
                        ResourceCapability::ViewDetails,
                        AccessPurpose::Read,
                        None,
                    )
                    .await,
                Err(ResourceAccessError::AccountDeletionInProgress)
            ));
            assert!(matches!(
                service
                    .authorize_for_purpose_with_opening_standing(
                        &context,
                        None,
                        &target,
                        ResourceCapability::ViewDetails,
                        AccessPurpose::Read,
                        None,
                    )
                    .await,
                Err(ResourceAccessError::Store(
                    ResourceAccessStoreError::Unavailable
                ))
            ));
        },
    )
    .await;
    assert!(matches!(standing, Ok(None)));
    assert!(published.get().is_none());
}

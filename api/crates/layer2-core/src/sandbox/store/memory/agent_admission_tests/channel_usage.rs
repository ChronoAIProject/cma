use super::*;
use crate::resource_access::{ResourceActor, ResourceOwner, ResourcePolicyRecord};
use crate::sandbox::{
    channel_usage::*,
    store::{AgentChannelUsageStore, PageRequest},
};

mod historical_tests;
mod inventory_tests;
mod service_tests;

fn reference(id: &str, generation: u64, previous: Option<&str>) -> ChannelBindingReference {
    ChannelBindingReference {
        binding_id: id.into(),
        bridge_id: "bridge-one".into(),
        partition_id: "partition-one".into(),
        generation,
        previous_binding_id: previous.map(str::to_owned),
    }
}
async fn mutation(
    store: &InMemorySandboxStore,
    id: &AgentId,
    change: ChannelUsageChange,
    reason: ChannelBindingChangeReason,
    key: &str,
) -> ChannelUsageMutation {
    let snapshot = store.agent_channel_usage_snapshot(id).await.unwrap();
    ChannelUsageMutation {
        creation: snapshot.state.creation,
        policy_fence: snapshot.provenance.resource.fence(),
        expected_revision: snapshot.state.revision,
        key_sha256: crate::profiles::content_digest(&key).unwrap(),
        actor: ResourceActor::Human {
            subject: SubjectId::new("owner"),
        },
        change,
        reason,
        at: "2026-09-05T00:01:00Z".into(),
    }
}
async fn append(
    store: &InMemorySandboxStore,
    id: &AgentId,
    change: ChannelUsageChange,
    reason: ChannelBindingChangeReason,
    key: &str,
) -> ChannelUsageEvent {
    store
        .record_agent_channel_usage(mutation(store, id, change, reason, key).await)
        .await
        .unwrap()
}
async fn attach(store: &InMemorySandboxStore, id: &AgentId) -> ChannelUsageEvent {
    append(
        store,
        id,
        ChannelUsageChange::Attach {
            binding: reference("binding-one", 1, None),
        },
        ChannelBindingChangeReason::Attachment,
        "attach",
    )
    .await
}

#[tokio::test]
async fn channel_usage_manual_and_trigger_origins_survive_attach_use_reset_detach_and_retirement() {
    for origin in [
        AgentOrigin::Manual,
        AgentOrigin::Trigger {
            trigger_id: "trigger-one".into(),
            launch_id: "launch-one".into(),
        },
    ] {
        let store = ready_store(3).await;
        let mut request = admission("channel-usage-origin");
        request.origin = origin.clone();
        request.created_by = Some(ResourceActor::Human {
            subject: SubjectId::new("creator"),
        });
        let creation = created(store.admit_agent(request).await.unwrap());
        let id = &creation.agent.id;
        let original = store.agent_channel_usage_snapshot(id).await.unwrap();
        assert_eq!(original.state.summary(), ChannelUsageSummary::default());
        let attached = attach(&store, id).await;
        assert!(attached.after.summary().active);
        assert!(attached.after.summary().has_history);
        assert!(attached.after.summary().first_used_at.is_none());
        append(
            &store,
            id,
            ChannelUsageChange::Use {
                binding_id: "binding-one".into(),
            },
            ChannelBindingChangeReason::AcceptedCommand,
            "first-use",
        )
        .await;
        let reset = append(
            &store,
            id,
            ChannelUsageChange::Replace {
                before_binding_id: "binding-one".into(),
                binding: reference("binding-two", 2, Some("binding-one")),
            },
            ChannelBindingChangeReason::Reset,
            "reset",
        )
        .await;
        assert_eq!(reset.predecessor, Some(reference("binding-one", 1, None)));
        assert_eq!(
            reset.before.active_bindings[0].reference.binding_id,
            "binding-one"
        );
        assert_eq!(
            reset.after.active_bindings[0].reference.binding_id,
            "binding-two"
        );
        assert_eq!(
            reset.after.first_used_at.as_deref(),
            Some("2026-09-05T00:01:00Z")
        );
        assert!(reset.after.active_bindings[0].first_used_at.is_none());
        // Runtime/lifecycle and profile changes retain the independent facts.
        {
            let mut state = store.lock();
            state.agents.get_mut(id).unwrap().title = Some("later-title".into());
            state.agents.get_mut(id).unwrap().profile.revision += 1;
            state.agents.get_mut(id).unwrap().status = AgentStatus::Deleted;
            state
                .sandboxes
                .get_mut(&creation.agent.sandbox_id)
                .unwrap()
                .retired_at = Some("2026-09-05T00:01:00Z".into());
        }
        append(
            &store,
            id,
            ChannelUsageChange::Detach {
                binding_id: "binding-two".into(),
            },
            ChannelBindingChangeReason::AdministrativeIntervention,
            "detach",
        )
        .await;
        let (retained, history) = store
            .agent_channel_usage_history(id, &PageRequest::new(10, None).unwrap())
            .await
            .unwrap();
        assert!(!retained.state.summary().active);
        assert!(retained.state.summary().has_history);
        assert_eq!(retained.state.creation, original.state.creation);
        assert_eq!(retained.state.creation.provisioning_origin, origin);
        assert_eq!(history.items.len(), 4);
        assert_eq!(
            history.items[3].reason,
            ChannelBindingChangeReason::AdministrativeIntervention
        );
        assert_eq!(store.lock().agent_logs[id], vec![creation.initial_log]);
        assert_eq!(
            store.lock().agents[id].conversation,
            creation.agent.conversation
        );
        assert!(store.lock().resource_shares.is_empty());
    }
}

#[tokio::test]
async fn channel_usage_concurrent_retry_and_later_replay_keep_exact_original_event() {
    let store = ready_store(3).await;
    let creation = created(store.admit_agent(admission("usage-retry")).await.unwrap());
    let id = &creation.agent.id;
    let request = mutation(
        &store,
        id,
        ChannelUsageChange::Attach {
            binding: reference("binding-one", 1, None),
        },
        ChannelBindingChangeReason::Attachment,
        "stable-key",
    )
    .await;
    let (left, right) = tokio::join!(
        store.record_agent_channel_usage(request.clone()),
        store.record_agent_channel_usage(request.clone())
    );
    let event = left.unwrap();
    assert_eq!(right.unwrap(), event);
    append(
        &store,
        id,
        ChannelUsageChange::Detach {
            binding_id: "binding-one".into(),
        },
        ChannelBindingChangeReason::Detachment,
        "detach",
    )
    .await;
    let mut retry = request.clone();
    retry.at = "2026-09-05T00:09:00Z".into();
    assert_eq!(
        store.record_agent_channel_usage(retry).await.unwrap(),
        event
    );
    let mut changed = request.clone();
    changed.actor = ResourceActor::Human {
        subject: SubjectId::new("different-actor"),
    };
    assert_eq!(
        store.record_agent_channel_usage(changed).await.unwrap_err(),
        SandboxStoreError::Conflict
    );
    let mut api = request.clone();
    api.actor = ResourceActor::Api {
        subject: SubjectId::new("owner"),
        delegation_id: Some("original".into()),
    };
    let snapshot = store.agent_channel_usage_snapshot(id).await.unwrap();
    let api_event = plan_channel_usage(&api, &snapshot.provenance, &event.before, None).unwrap();
    assert_eq!(api.replay(api_event.clone()).unwrap(), api_event);
    let mut delegated = api;
    delegated.actor = ResourceActor::Api {
        subject: SubjectId::new("owner"),
        delegation_id: Some("other".into()),
    };
    assert_eq!(
        delegated.replay(api_event).unwrap_err(),
        SandboxStoreError::Conflict
    );
    let state = store.lock();
    assert_eq!(state.channel_usage_events.len(), 2);
    assert_eq!(state.agent_channel_usage[id].state.revision, 2);
    assert!(state.agent_channel_usage[id]
        .state
        .active_bindings
        .is_empty());
}

#[tokio::test]
async fn channel_usage_policy_revocation_blocks_stale_append_and_stale_replay() {
    let store = ready_store(3).await;
    let creation = created(store.admit_agent(admission("usage-revoke")).await.unwrap());
    let id = &creation.agent.id;
    let request = mutation(
        &store,
        id,
        ChannelUsageChange::Attach {
            binding: reference("binding-one", 1, None),
        },
        ChannelBindingChangeReason::Attachment,
        "attach",
    )
    .await;
    let event = store
        .record_agent_channel_usage(request.clone())
        .await
        .unwrap();
    let use_request = mutation(
        &store,
        id,
        ChannelUsageChange::Use {
            binding_id: "binding-one".into(),
        },
        ChannelBindingChangeReason::AcceptedCommand,
        "use",
    )
    .await;
    store.lock().resource_policies.insert(
        creation.agent.sandbox_id.clone(),
        ResourcePolicyRecord {
            sandbox_id: creation.agent.sandbox_id.clone(),
            sandbox_created_at: NOW.into(),
            owner: ResourceOwner::Person {
                subject: SubjectId::new("owner"),
            },
            organization_evidence: None,
            revision: 1,
        },
    );
    assert_eq!(
        store
            .record_agent_channel_usage(use_request)
            .await
            .unwrap_err(),
        SandboxStoreError::Conflict
    );
    assert_eq!(
        store
            .record_agent_channel_usage(request.clone())
            .await
            .unwrap_err(),
        SandboxStoreError::Conflict
    );
    let mut fresh = request;
    fresh.policy_fence = store
        .agent_channel_usage_snapshot(id)
        .await
        .unwrap()
        .provenance
        .resource
        .fence();
    assert_eq!(fresh.policy_fence.policy_revision, 1);
    let mut future = fresh.clone();
    future.policy_fence.policy_revision = 2;
    assert_eq!(
        store
            .record_agent_channel_usage(future)
            .await
            .unwrap_err(),
        SandboxStoreError::Conflict
    );
    assert_eq!(
        store.record_agent_channel_usage(fresh).await.unwrap(),
        event
    );
    assert_eq!(store.lock().channel_usage_events.len(), 1);
}

#[tokio::test]
async fn channel_mutation_requires_the_reason_and_exact_replacement_link() {
    let store = ready_store(3).await;
    let id = created(
        store
            .admit_agent(admission("usage-reason-proof"))
            .await
            .unwrap(),
    )
    .agent
    .id;
    attach(&store, &id).await;
    let snapshot = store.agent_channel_usage_snapshot(&id).await.unwrap();
    let recorded = reference("binding-one", 1, None);
    let replacement = reference("binding-two", 2, Some("binding-one"));

    for (change, reason, predecessor) in [
        (
            ChannelUsageChange::Attach {
                binding: reference("other", 1, None),
            },
            ChannelBindingChangeReason::AcceptedCommand,
            None,
        ),
        (
            ChannelUsageChange::Use {
                binding_id: "binding-one".into(),
            },
            ChannelBindingChangeReason::AdministrativeIntervention,
            None,
        ),
        (
            ChannelUsageChange::Replace {
                before_binding_id: "binding-one".into(),
                binding: replacement.clone(),
            },
            ChannelBindingChangeReason::Detachment,
            Some(recorded.clone()),
        ),
        (
            ChannelUsageChange::Replace {
                before_binding_id: "other".into(),
                binding: replacement.clone(),
            },
            ChannelBindingChangeReason::Reset,
            Some(recorded.clone()),
        ),
    ] {
        let request = mutation(&store, &id, change, reason, "bad-reason").await;
        assert!(matches!(
            plan_channel_usage(&request, &snapshot.provenance, &snapshot.state, predecessor),
            Err(SandboxStoreError::InvalidTransaction(
                "invalid channel usage facts"
            ))
        ));
    }

    let request = mutation(
        &store,
        &id,
        ChannelUsageChange::Replace {
            before_binding_id: "binding-one".into(),
            binding: replacement,
        },
        ChannelBindingChangeReason::Rebind,
        "valid-reason",
    )
    .await;
    let accepted = plan_channel_usage(
        &request,
        &snapshot.provenance,
        &snapshot.state,
        Some(recorded),
    )
    .unwrap();
    assert_eq!(
        accepted.after.active_bindings[0].reference.binding_id,
        "binding-two"
    );
    assert_eq!(accepted.after.revision, 2);
}

#[tokio::test]
async fn channel_mutation_checks_original_actor_and_sandbox_fence() {
    let store = ready_store(3).await;
    let id = created(
        store
            .admit_agent(admission("usage-mutation-proof"))
            .await
            .unwrap(),
    )
    .agent
    .id;
    let mut request = mutation(
        &store,
        &id,
        ChannelUsageChange::Attach {
            binding: reference("binding-one", 1, None),
        },
        ChannelBindingChangeReason::Attachment,
        "actor-check",
    )
    .await;

    let padded = ResourceActor::Api {
        subject: SubjectId(" owner ".into()),
        delegation_id: Some(" delegate ".into()),
    };
    request.actor = padded.clone();
    request.validate().unwrap();
    request.actor = ResourceActor::Human {
        subject: SubjectId("é".repeat(128)),
    };
    request.validate().unwrap();
    let refused = |req: &ChannelUsageMutation| {
        assert!(matches!(
            req.validate(),
            Err(SandboxStoreError::InvalidTransaction(
                "invalid channel usage facts"
            ))
        ));
    };
    for actor in [
        ResourceActor::Human {
            subject: SubjectId("é".repeat(129)),
        },
        ResourceActor::Human {
            subject: SubjectId("\u{2003}".into()),
        },
        ResourceActor::Api {
            subject: SubjectId("owner".into()),
            delegation_id: Some("ok\u{0085}".into()),
        },
        ResourceActor::Trigger {
            subject: SubjectId("owner".into()),
            launch_id: crate::LaunchId("launch".into()),
        },
    ] {
        request.actor = actor;
        refused(&request);
    }
    for bad_index in 0..5 {
        let mut fields = ["bridge", "grant", "platform", "chat", "sender"].map(str::to_owned);
        fields[bad_index].clear();
        let [bridge_id, grant_id, platform, chat_id, sender_id] = fields;
        request.actor = ResourceActor::Channel {
            bridge_id,
            grant_id,
            platform,
            chat_id,
            sender_id,
        };
        refused(&request);
    }
    request.actor = ResourceActor::Channel {
        bridge_id: "bridge-one".into(),
        grant_id: "grant".into(),
        platform: "telegram".into(),
        chat_id: "chat".into(),
        sender_id: "sender".into(),
    };
    request.validate().unwrap();

    request.actor = padded;
    request.expected_revision = i64::MAX as u64 - 1;
    request.validate().unwrap();
    request.expected_revision += 1;
    refused(&request);
    request.expected_revision = 0;

    let fence = request.policy_fence.clone();
    request.policy_fence.sandbox_id = crate::SandboxId("another-sandbox".into());
    refused(&request);
    request.policy_fence = fence.clone();
    request.policy_fence.sandbox_created_at = "2026-09-04T00:00:00Z".into();
    refused(&request);
    request.policy_fence = fence;
    request.at = request.creation.agent_created_at.clone();
    request.validate().unwrap();
    request.at = "2026-09-04T00:00:00Z".into();
    refused(&request);
    request.at = "malformed".into();
    refused(&request);
}

#[tokio::test]
async fn channel_event_exposes_exact_introduction_and_detachment() {
    let store = ready_store(3).await;
    let id = created(
        store
            .admit_agent(admission("usage-event-proof"))
            .await
            .unwrap(),
    )
    .agent
    .id;
    let attached = attach(&store, &id).await;
    assert_eq!(attached.after.revision, 1);
    assert_eq!(attached.detached_at, None);
    assert_eq!(
        attached.change.introduced_binding(),
        Some(&reference("binding-one", 1, None))
    );

    let used = append(
        &store,
        &id,
        ChannelUsageChange::Use {
            binding_id: "binding-one".into(),
        },
        ChannelBindingChangeReason::AcceptedCommand,
        "usage-event-use",
    )
    .await;
    assert_eq!(used.after.revision, 2);
    assert_eq!(used.detached_at, None);
    assert_eq!(used.change.introduced_binding(), None);

    let next = reference("binding-two", 2, Some("binding-one"));
    let replaced = append(
        &store,
        &id,
        ChannelUsageChange::Replace {
            before_binding_id: "binding-one".into(),
            binding: next.clone(),
        },
        ChannelBindingChangeReason::Reset,
        "usage-event-replace",
    )
    .await;
    assert_eq!(
        replaced.detached_at.as_deref(),
        Some("2026-09-05T00:01:00Z")
    );
    assert_eq!(replaced.change.introduced_binding(), Some(&next));

    let latest = store.agent_channel_usage_snapshot(&id).await.unwrap();
    let exhausted = AgentChannelUsageState {
        revision: i64::MAX as u64,
        ..latest.state
    };
    let actor = ResourceActor::Human {
        subject: SubjectId::new("owner"),
    };
    assert!(matches!(
        plan_retained_channel_detachment(
            &exhausted,
            &next,
            &actor,
            &"d".repeat(64),
            ChannelBindingChangeReason::Detachment,
            "2026-09-05T00:02:00Z"
        ),
        Err(SandboxStoreError::Conflict)
    ));
    let detached = append(
        &store,
        &id,
        ChannelUsageChange::Detach {
            binding_id: "binding-two".into(),
        },
        ChannelBindingChangeReason::Detachment,
        "usage-event-detach",
    )
    .await;
    assert_eq!(
        detached.detached_at.as_deref(),
        Some("2026-09-05T00:01:00Z")
    );
    assert_eq!(detached.change.introduced_binding(), None);
}

#[tokio::test]
async fn channel_state_validates_the_retained_header_and_exact_usage_window() {
    let store = ready_store(3).await;
    let id = created(
        store
            .admit_agent(admission("usage-state-proof"))
            .await
            .unwrap(),
    )
    .agent
    .id;
    let empty = store.agent_channel_usage_snapshot(&id).await.unwrap().state;
    assert!(empty.validate().is_ok());
    assert_eq!(empty.summary(), ChannelUsageSummary::default());

    let mut full = attach(&store, &id).await.after;
    full.revision = i64::MAX as u64;
    let exemplar = full.active_bindings[0].clone();
    for index in 1..MAX_ACTIVE_CHANNEL_BINDINGS {
        let mut row = exemplar.clone();
        row.reference.binding_id = format!("retained-{index}");
        full.active_bindings.push(row);
    }
    let at = full.last_changed_at.clone().unwrap();
    full.first_used_at = Some(at.clone());
    full.last_used_at = Some(at.clone());
    assert!(full.validate().is_ok());
    assert_eq!(
        full.summary(),
        ChannelUsageSummary {
            active: true,
            has_history: true,
            first_used_at: Some(at.clone()),
            last_used_at: Some(at.clone()),
        }
    );

    let mut detached = full.clone();
    detached.active_bindings.clear();
    assert!(detached.validate().is_ok());
    assert!(!detached.summary().active);
    assert!(detached.summary().has_history);

    for invalid in [
        AgentChannelUsageState {
            schema_version: 2,
            ..empty.clone()
        },
        AgentChannelUsageState {
            revision: 1,
            ..empty
        },
        AgentChannelUsageState {
            revision: u64::MAX,
            ..full.clone()
        },
        AgentChannelUsageState {
            first_used_at: None,
            ..full.clone()
        },
        AgentChannelUsageState {
            first_used_at: Some("bad-time".into()),
            ..full.clone()
        },
        AgentChannelUsageState {
            last_used_at: Some("2026-09-04T00:00:00Z".into()),
            ..full.clone()
        },
        AgentChannelUsageState {
            last_used_at: Some("2026-09-06T00:00:00Z".into()),
            ..full.clone()
        },
    ] {
        assert!(matches!(
            invalid.validate(),
            Err(SandboxStoreError::Corrupt(_))
        ));
    }
    let mut above_limit = full;
    let mut extra = exemplar;
    extra.reference.binding_id = "beyond-cap".into();
    above_limit.active_bindings.push(extra);
    assert!(matches!(
        above_limit.validate(),
        Err(SandboxStoreError::Corrupt(_))
    ));
}

#[tokio::test]
async fn channel_state_checks_active_references_and_aggregate_bounds() {
    let store = ready_store(3).await;
    let id = created(
        store
            .admit_agent(admission("usage-active-proof"))
            .await
            .unwrap(),
    )
    .agent
    .id;
    let mut state = attach(&store, &id).await.after;
    let at = state.last_changed_at.clone().unwrap();
    state.first_used_at = Some(at.clone());
    state.last_used_at = Some(at.clone());
    state.active_bindings[0].first_used_at = Some(at.clone());
    state.active_bindings[0].last_used_at = Some(at.clone());
    assert!(state.validate().is_ok());

    let mut duplicate = state.clone();
    duplicate
        .active_bindings
        .push(state.active_bindings[0].clone());
    let mut missing_aggregate = state.clone();
    missing_aggregate.first_used_at = None;
    missing_aggregate.last_used_at = None;
    let mut malformed = state.clone();
    malformed.active_bindings[0].first_used_at = Some("bad-time".into());
    let mut early_aggregate_end = state.clone();
    early_aggregate_end.last_used_at = Some("2026-09-05T00:00:30Z".into());
    early_aggregate_end.first_used_at = early_aggregate_end.last_used_at.clone();
    let mut after_change = state.clone();
    after_change.active_bindings[0].attached_at = "2026-09-05T00:02:00Z".into();
    for invalid in [
        duplicate,
        missing_aggregate,
        malformed,
        early_aggregate_end,
        after_change,
    ] {
        assert!(matches!(
            invalid.validate(),
            Err(SandboxStoreError::Corrupt(_))
        ));
    }
}

#[test]
fn channel_reference_validation_preserves_the_exact_wire_bounds() {
    let mut first = reference("Az0_-.:", 1, None);
    first.bridge_id = "a".repeat(128);
    assert!(first.validate().is_ok());
    let last = reference("last", i64::MAX as u64, Some("old"));
    assert!(last.validate().is_ok());

    let mut too_long = first.clone();
    too_long.bridge_id.push('a');
    let mut multibyte = first.clone();
    multibyte.partition_id = "café".into();
    for invalid in [
        too_long,
        multibyte,
        reference("other", 0, None),
        reference("other", i64::MAX as u64 + 1, Some("old")),
        reference("other", 1, Some("old")),
        reference("other", 2, None),
        reference("other", 2, Some("other")),
        reference("other", 2, Some("bad/path")),
    ] {
        assert!(matches!(
            invalid.validate(),
            Err(SandboxStoreError::InvalidTransaction(
                "invalid channel usage facts"
            ))
        ));
    }
}

#[tokio::test]
async fn channel_usage_invalid_lineage_duplicate_binding_and_capacity_leave_no_partial_facts() {
    let store = ready_store(3).await;
    let creation = created(store.admit_agent(admission("usage-invalid")).await.unwrap());
    let id = &creation.agent.id;
    attach(&store, id).await;
    for index in 1..MAX_ACTIVE_CHANNEL_BINDINGS {
        let mut binding = reference(&format!("binding-{index}"), 1, None);
        binding.partition_id = format!("partition-{index}");
        append(
            &store,
            id,
            ChannelUsageChange::Attach { binding },
            ChannelBindingChangeReason::Attachment,
            &format!("attach-{index}"),
        )
        .await;
    }
    let duplicate = mutation(
        &store,
        id,
        ChannelUsageChange::Attach {
            binding: reference("binding-one", 1, None),
        },
        ChannelBindingChangeReason::Attachment,
        "duplicate-id",
    )
    .await;
    assert_eq!(
        store.record_agent_channel_usage(duplicate).await.unwrap_err(),
        SandboxStoreError::Conflict
    );
    let snapshot = store.agent_channel_usage_snapshot(id).await.unwrap();
    assert_eq!(
        snapshot.state.active_bindings.len(),
        MAX_ACTIVE_CHANNEL_BINDINGS
    );
    let next = reference("replacement", 2, Some("binding-one"));
    let replacement = mutation(
        &store,
        id,
        ChannelUsageChange::Replace {
            before_binding_id: "binding-one".into(),
            binding: next.clone(),
        },
        ChannelBindingChangeReason::Rebind,
        "replace-one",
    )
    .await;
    let event = plan_channel_usage(
        &replacement,
        &snapshot.provenance,
        &snapshot.state,
        Some(reference("binding-one", 1, None)),
    )
    .unwrap();
    assert_eq!(
        event.after.active_bindings.len(),
        MAX_ACTIVE_CHANNEL_BINDINGS
    );
    assert!(event
        .after
        .active_bindings
        .iter()
        .any(|binding| binding.reference == next));
    let occupied = mutation(
        &store,
        id,
        ChannelUsageChange::Attach {
            binding: reference("new-partition", 1, None),
        },
        ChannelBindingChangeReason::Attachment,
        "full-before-partition",
    )
    .await;
    assert!(matches!(
        plan_channel_usage(&occupied, &snapshot.provenance, &snapshot.state, None),
        Err(SandboxStoreError::InvalidTransaction("invalid channel usage facts"))
    ));
    let before = store.lock().clone();
    for binding in [
        reference("overflow", 1, None),
        reference("skipped-generation", 3, Some("binding-one")),
    ] {
        let request = mutation(
            &store,
            id,
            ChannelUsageChange::Attach { binding },
            ChannelBindingChangeReason::Attachment,
            "invalid",
        )
        .await;
        assert!(store.record_agent_channel_usage(request).await.is_err());
    }
    let mut forged = mutation(
        &store,
        id,
        ChannelUsageChange::Use {
            binding_id: "binding-one".into(),
        },
        ChannelBindingChangeReason::AcceptedCommand,
        "forged",
    )
    .await;
    forged.creation.creation_origin = crate::sandbox::AgentCreationOrigin::LegacyUnknown;
    assert!(store.record_agent_channel_usage(forged).await.is_err());
    let state = store.lock();
    assert_eq!(state.agent_channel_usage, before.agent_channel_usage);
    assert_eq!(state.channel_usage_events, before.channel_usage_events);
    assert_eq!(state.agents, before.agents);
    assert_eq!(state.resource_shares, before.resource_shares);
}

#[tokio::test]
async fn channel_usage_history_checks_hidden_lookahead_gaps_and_latest_summary() {
    let store = ready_store(3).await;
    let creation = created(
        store
            .admit_agent(admission("usage-corruption"))
            .await
            .unwrap(),
    );
    let id = &creation.agent.id;
    attach(&store, id).await;
    append(
        &store,
        id,
        ChannelUsageChange::Use {
            binding_id: "binding-one".into(),
        },
        ChannelBindingChangeReason::AcceptedCommand,
        "use",
    )
    .await;
    append(
        &store,
        id,
        ChannelUsageChange::Detach {
            binding_id: "binding-one".into(),
        },
        ChannelBindingChangeReason::Detachment,
        "detach",
    )
    .await;
    let page = PageRequest::new(1, None).unwrap();
    let first = store
        .agent_channel_usage_history(id, &page)
        .await
        .unwrap()
        .1;
    assert_eq!(first.next.as_deref(), Some("1"));
    let final_page = store
        .agent_channel_usage_history(id, &PageRequest::new(2, first.next).unwrap())
        .await
        .unwrap()
        .1;
    assert_eq!(final_page.items.len(), 2);
    assert!(final_page.next.is_none());
    assert_eq!(final_page.items[0].after.revision, 2);
    assert_eq!(final_page.items[1].after.revision, 3);
    let complete = store
        .agent_channel_usage_history(id, &PageRequest::new(1, Some("3".into())).unwrap())
        .await
        .unwrap()
        .1;
    assert!(complete.items.is_empty() && complete.next.is_none());
    assert!(matches!(
        store
            .agent_channel_usage_history(id, &PageRequest::new(1, Some("4".into())).unwrap())
            .await,
        Err(SandboxStoreError::InvalidPage)
    ));
    let snapshot = store.agent_channel_usage_snapshot(id).await.unwrap();
    assert!(matches!(
        crate::sandbox::store::channel_usage_page(
            &snapshot,
            &PageRequest::new(2, Some("1".into())).unwrap(),
            Some(&final_page.items[0]),
            final_page.items.clone(),
        ),
        Err(SandboxStoreError::Corrupt(_))
    ));

    let mut different = snapshot.clone();
    different.state.last_changed_at = Some("2026-09-05T00:59:00Z".into());
    different.validate(id).unwrap();
    let whole = PageRequest::new(3, None).unwrap();
    let events = store.agent_channel_usage_history(id, &whole).await.unwrap().1;
    assert!(matches!(
        crate::sandbox::store::channel_usage_page(&different, &whole, None, events.items),
        Err(SandboxStoreError::Corrupt(_))
    ));
    let key = (id.clone(), 2);
    let original = store.lock().channel_usage_events[&key].clone();
    store
        .lock()
        .channel_usage_events
        .get_mut(&key)
        .unwrap()
        .actor = ResourceActor::Human {
        subject: SubjectId::new("forged"),
    };
    assert!(matches!(
        store.agent_channel_usage_history(id, &page).await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    store.lock().channel_usage_events.remove(&key);
    assert!(matches!(
        store.agent_channel_usage_history(id, &page).await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    store.lock().channel_usage_events.insert(key, original);
    store
        .lock()
        .agent_channel_usage
        .get_mut(id)
        .unwrap()
        .state
        .last_used_at = None;
    assert!(matches!(
        store.agent_channel_usage_snapshot(id).await,
        Err(SandboxStoreError::Corrupt(_))
    ));
}

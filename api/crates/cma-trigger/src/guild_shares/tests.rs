use super::test_support::*;
use super::*;
use futures_util::future::join_all;
use layer2_core::{
    account_deletion::AvailableAccounts,
    authz::Authorization,
    sandbox::{AgentStatus, InMemorySandboxStore, QueuedAgentMessage},
    Caller, SubjectId,
};
use std::{collections::BTreeSet, sync::Arc};
use GuildShareState::{Active, Cancelled, Closed};

const NOW: &str = "2026-12-23T00:00:00Z";

#[tokio::test]
async fn repeated_and_concurrent_creation_yields_one_share() {
    let world = World::new();
    world.agents.live("agt_a", OWNER);
    let owner = caller(OWNER);
    let target = agent("agt_a");

    let shares: Vec<_> =
        join_all((0..16).map(|_| world.service.create(&owner, &target, WORKSPACE)))
            .await
            .into_iter()
            .map(Result::unwrap)
            .collect();

    assert_eq!(shares.iter().filter(|(_, created)| *created).count(), 1);
    assert!(shares.iter().all(|(share, _)| share == &shares[0].0));
    let (again, created) = world
        .service
        .create(&owner, &target, WORKSPACE)
        .await
        .unwrap();
    assert!(!created);
    assert_eq!(again, shares[0].0);
    assert_eq!(
        world.store.list(&owner.subject, None, 10).await.unwrap(),
        vec![again]
    );
}

#[tokio::test]
async fn a_cancelled_share_is_restored_under_its_id() {
    let world = World::new();
    let owner = caller(OWNER);
    let share = world.shared("agt_a").await;
    assert_eq!((share.state, share.mapping_version), (Active, 1));

    let cancelled = world
        .service
        .cancel(&owner, &share.share_id, 1)
        .await
        .unwrap();
    assert_eq!((cancelled.state, cancelled.mapping_version), (Cancelled, 2));

    let restored = world
        .service
        .restore(&owner, &share.share_id, 2)
        .await
        .unwrap();
    assert_eq!(restored.share_id, share.share_id);
    assert_eq!((restored.state, restored.mapping_version), (Active, 3));
    assert_eq!(restored, world.stored(&share.share_id).await);
}

#[tokio::test]
async fn each_owner_agent_and_workspace_has_its_own_random_id() {
    let world = World::new();
    world.agents.live("agt_a", OWNER);
    world.agents.live("agt_b", OWNER);
    world.agents.live("agt_c", OTHER);

    let mut ids = BTreeSet::new();
    for (subject, agent_id, workspace) in [
        (OWNER, "agt_a", WORKSPACE),
        (OWNER, "agt_a", "gws_beta"),
        (OWNER, "agt_b", WORKSPACE),
        (OTHER, "agt_c", WORKSPACE),
    ] {
        let (share, created) = world
            .service
            .create(&caller(subject), &agent(agent_id), workspace)
            .await
            .unwrap();
        assert!(created);
        assert!(layer2_core::document_artifacts::valid_id(
            share.share_id.as_str(),
            "gsh_"
        ));
        ids.insert(share.share_id);
    }
    assert_eq!(ids.len(), 4);
}

#[tokio::test]
async fn a_deleted_agent_closes_its_share_for_good() {
    let gone: [fn(&Agents); 3] = [
        |agents| agents.deleting("agt_a", OWNER),
        |agents| agents.deleted("agt_a", OWNER),
        |agents| agents.erase("agt_a"),
    ];
    for remove in gone {
        let world = World::new();
        let owner = caller(OWNER);
        let share = world.shared("agt_a").await;
        world.agents.live("agt_b", OWNER);
        remove(&world.agents);

        let closed = world.service.get(&owner, &share.share_id).await.unwrap();
        assert_eq!((closed.state, closed.mapping_version), (Closed, 2));
        assert_eq!(closed, world.stored(&share.share_id).await);

        let id = &share.share_id;
        let service = &world.service;
        assert_eq!(
            service.cancel(&owner, id, 2).await,
            Err(GuildShareError::Closed)
        );
        assert_eq!(
            service.restore(&owner, id, 2).await,
            Err(GuildShareError::Closed)
        );
        assert_eq!(
            service.replace_agent(&owner, id, 2, &agent("agt_b")).await,
            Err(GuildShareError::Closed)
        );
        assert_eq!(
            service.create(&owner, &agent("agt_a"), WORKSPACE).await,
            Err(GuildShareError::NotFound)
        );

        let (fresh, created) = service
            .create(&owner, &agent("agt_b"), WORKSPACE)
            .await
            .unwrap();
        assert!(created);
        assert_ne!(fresh.share_id, share.share_id);
        assert_eq!(world.stored(&share.share_id).await, closed);
    }
}

#[tokio::test]
async fn a_closed_share_is_never_handed_back_by_creation() {
    let world = World::new();
    let owner = caller(OWNER);
    let share = world.shared("agt_a").await;
    let closed = share.closed(NOW.into()).unwrap();
    world.store.replace(1, &closed).await.unwrap();

    assert_eq!(
        world
            .service
            .create(&owner, &agent("agt_a"), WORKSPACE)
            .await,
        Err(GuildShareError::Closed)
    );
    assert_eq!(world.stored(&share.share_id).await, closed);
}

#[tokio::test]
async fn replacing_the_agent_keeps_the_id_and_advances_the_version() {
    let world = World::new();
    let owner = caller(OWNER);
    let share = world.shared("agt_a").await;
    world.agents.live("agt_b", OWNER);

    let next = world
        .service
        .replace_agent(&owner, &share.share_id, 1, &agent("agt_b"))
        .await
        .unwrap();
    assert_eq!(next.share_id, share.share_id);
    assert_eq!(next.current_agent_id, agent("agt_b"));
    assert_eq!(next.agent_lineage, vec![agent("agt_a"), agent("agt_b")]);
    assert_eq!(next.previous_agent_id(), Some(&agent("agt_a")));
    assert_eq!((next.state, next.mapping_version), (Active, 2));

    world.agents.deleted("agt_a", OWNER);
    assert_eq!(
        world.service.get(&owner, &share.share_id).await.unwrap(),
        next
    );
}

#[tokio::test]
async fn concurrent_replacements_leave_one_current_agent() {
    let world = World::new();
    let owner = caller(OWNER);
    let share = world.shared("agt_a").await;
    world.agents.live("agt_b", OWNER);
    world.agents.live("agt_c", OWNER);
    let (b, c) = (agent("agt_b"), agent("agt_c"));

    let outcomes = join_all([&b, &c].map(|successor| {
        world
            .service
            .replace_agent(&owner, &share.share_id, 1, successor)
    }))
    .await;

    assert_eq!(outcomes.iter().filter(|outcome| outcome.is_ok()).count(), 1);
    assert!(outcomes.contains(&Err(GuildShareError::VersionConflict)));
    let stored = world.stored(&share.share_id).await;
    assert_eq!(stored.mapping_version, 2);
    assert_eq!(stored.agent_lineage.len(), 2);
    assert_eq!(stored.agent_lineage.last(), Some(&stored.current_agent_id));
}

#[tokio::test]
async fn late_requests_cannot_overwrite_newer_state() {
    let world = World::new();
    let owner = caller(OWNER);
    let share = world.shared("agt_a").await;
    world.agents.live("agt_b", OWNER);
    let id = &share.share_id;
    let service = &world.service;
    let cancelled = service.cancel(&owner, id, 1).await.unwrap();

    assert_eq!(
        service.cancel(&owner, id, 1).await,
        Err(GuildShareError::VersionConflict)
    );
    assert_eq!(
        service.restore(&owner, id, 1).await,
        Err(GuildShareError::VersionConflict)
    );
    assert_eq!(
        service.replace_agent(&owner, id, 1, &agent("agt_b")).await,
        Err(GuildShareError::VersionConflict)
    );
    let (late, created) = service
        .create(&owner, &agent("agt_a"), WORKSPACE)
        .await
        .unwrap();
    assert!(!created);
    assert_eq!(late, cancelled);
    assert_eq!(world.stored(id).await, cancelled);

    let restored = service.restore(&owner, id, 2).await.unwrap();
    assert_eq!(
        service.restore(&owner, id, 2).await,
        Err(GuildShareError::VersionConflict)
    );
    assert_eq!(
        service.restore(&owner, id, 3).await,
        Err(GuildShareError::StateConflict)
    );
    assert_eq!(world.stored(id).await, restored);
}

#[tokio::test]
async fn an_agent_belongs_to_one_share_per_workspace() {
    let world = World::new();
    let owner = caller(OWNER);
    let first = world.shared("agt_a").await;
    let second = world.shared("agt_b").await;
    assert_ne!(first.share_id, second.share_id);

    assert_eq!(
        world
            .service
            .replace_agent(&owner, &first.share_id, 1, &agent("agt_b"))
            .await,
        Err(GuildShareError::AgentAlreadyShared)
    );
    assert_eq!(world.stored(&first.share_id).await, first);

    world.agents.live("agt_c", OWNER);
    world
        .service
        .create(&owner, &agent("agt_c"), "gws_beta")
        .await
        .unwrap();
    world
        .service
        .replace_agent(&owner, &first.share_id, 1, &agent("agt_c"))
        .await
        .unwrap();

    assert_eq!(
        world
            .service
            .create(&owner, &agent("agt_a"), WORKSPACE)
            .await,
        Err(GuildShareError::AgentSuperseded)
    );
}

#[tokio::test]
async fn handover_is_pending_until_the_replaced_agent_is_quiet() {
    let world = World::new();
    let owner = caller(OWNER);
    let share = world.shared("agt_a").await;
    let id = &share.share_id;
    let pending = || async {
        let resolution = world.service.resolve(id).await.unwrap().unwrap();
        assert_eq!(resolution.share.current_agent_id, agent("agt_b"));
        resolution.handover_pending
    };
    assert!(
        !world
            .service
            .resolve(id)
            .await
            .unwrap()
            .unwrap()
            .handover_pending
    );

    world.agents.busy("agt_a", OWNER);
    world.agents.live("agt_b", OWNER);
    world
        .service
        .replace_agent(&owner, id, 1, &agent("agt_b"))
        .await
        .unwrap();
    assert!(pending().await);

    world.agents.live("agt_a", OWNER);
    assert!(!pending().await);
    world
        .agents
        .set("agt_a", OWNER, AgentPresence::Deleting, true);
    assert!(pending().await);
    world.agents.deleted("agt_a", OWNER);
    assert!(!pending().await);
    world.agents.erase("agt_a");
    assert!(!pending().await);
}

#[tokio::test]
async fn a_second_replacement_waits_for_the_first_handover() {
    let world = World::new();
    let owner = caller(OWNER);
    let share = world.shared("agt_a").await;
    let id = &share.share_id;
    world.agents.busy("agt_a", OWNER);
    world.agents.live("agt_b", OWNER);
    world.agents.live("agt_c", OWNER);
    let first = world
        .service
        .replace_agent(&owner, id, 1, &agent("agt_b"))
        .await
        .unwrap();

    assert_eq!(
        world
            .service
            .replace_agent(&owner, id, 2, &agent("agt_c"))
            .await,
        Err(GuildShareError::HandoverPending)
    );
    assert_eq!(world.stored(id).await, first);
    assert!(
        world
            .service
            .resolve(id)
            .await
            .unwrap()
            .unwrap()
            .handover_pending
    );

    world.agents.live("agt_a", OWNER);
    let second = world
        .service
        .replace_agent(&owner, id, 2, &agent("agt_c"))
        .await
        .unwrap();
    assert_eq!(
        second.agent_lineage,
        vec![agent("agt_a"), agent("agt_b"), agent("agt_c")]
    );
    assert_eq!(second.previous_agent_id(), Some(&agent("agt_b")));
}

#[tokio::test]
async fn a_former_agent_cannot_return_and_the_lineage_is_bounded() {
    let world = World::new();
    let owner = caller(OWNER);
    let share = world.shared("agt_a").await;
    let id = &share.share_id;
    world.agents.live("agt_b", OWNER);
    let replaced = world
        .service
        .replace_agent(&owner, id, 1, &agent("agt_b"))
        .await
        .unwrap();

    for former in ["agt_a", "agt_b"] {
        assert_eq!(
            world
                .service
                .replace_agent(&owner, id, 2, &agent(former))
                .await,
            Err(GuildShareError::SuccessorInLineage)
        );
    }
    assert_eq!(world.stored(id).await, replaced);

    let mut full = replaced.clone();
    full.agent_lineage = (0..MAX_AGENT_LINEAGE)
        .map(|index| agent(&format!("agt_{index:03}")))
        .collect();
    full.current_agent_id = full.agent_lineage.last().unwrap().clone();
    full.mapping_version = 3;
    world.store.replace(2, &full).await.unwrap();
    world.agents.live(full.current_agent_id.as_str(), OWNER);
    world.agents.live("agt_new", OWNER);

    assert_eq!(
        world
            .service
            .replace_agent(&owner, id, 3, &agent("agt_new"))
            .await,
        Err(GuildShareError::LineageFull)
    );
    assert_eq!(world.stored(id).await, full);
}

#[tokio::test]
async fn an_unreadable_agent_never_closes_a_share() {
    let world = World::new();
    let owner = caller(OWNER);
    let share = world.shared("agt_a").await;
    let id = &share.share_id;
    let service = &world.service;
    world.agents.live("agt_b", OWNER);
    world.agents.live("agt_c", OWNER);
    let unavailable = Err(GuildShareError::Unavailable);

    world.agents.unreadable("agt_a", true);
    assert_eq!(service.get(&owner, id).await, unavailable);
    assert_eq!(
        service.list(&owner, None, 10).await,
        Err(GuildShareError::Unavailable)
    );
    assert_eq!(service.cancel(&owner, id, 1).await, unavailable);
    assert_eq!(
        service.replace_agent(&owner, id, 1, &agent("agt_b")).await,
        unavailable
    );
    assert_eq!(
        service.create(&owner, &agent("agt_a"), WORKSPACE).await,
        Err(GuildShareError::Unavailable)
    );
    assert_eq!(service.resolve(id).await, Err(GuildShareError::Unavailable));
    assert_eq!(world.stored(id).await, share);

    world.agents.unreadable("agt_a", false);
    assert_eq!(service.get(&owner, id).await.unwrap(), share);

    let replaced = service
        .replace_agent(&owner, id, 1, &agent("agt_b"))
        .await
        .unwrap();
    world.agents.unreadable("agt_a", true);
    assert_eq!(service.resolve(id).await, Err(GuildShareError::Unavailable));
    assert_eq!(
        service.replace_agent(&owner, id, 2, &agent("agt_c")).await,
        unavailable
    );
    assert_eq!(world.stored(id).await, replaced);
}

#[tokio::test]
async fn a_successor_deleted_during_replacement_is_never_handed_out() {
    // Deleted between the ownership check and the write.
    let world = World::new();
    let owner = caller(OWNER);
    let share = world.shared("agt_a").await;
    world.agents.live("agt_b", OWNER);
    world.agents.delete_after("agt_b", 1);
    let replaced = world
        .service
        .replace_agent(&owner, &share.share_id, 1, &agent("agt_b"))
        .await
        .unwrap();
    assert_eq!((replaced.state, replaced.mapping_version), (Closed, 3));
    assert_eq!(replaced, world.stored(&share.share_id).await);

    // Deleted after the replacement was confirmed.
    let world = World::new();
    let share = world.shared("agt_a").await;
    world.agents.live("agt_b", OWNER);
    world.agents.delete_after("agt_b", 2);
    let replaced = world
        .service
        .replace_agent(&owner, &share.share_id, 1, &agent("agt_b"))
        .await
        .unwrap();
    assert_eq!((replaced.state, replaced.mapping_version), (Active, 2));

    let resolution = world
        .service
        .resolve(&share.share_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (resolution.share.state, resolution.share.mapping_version),
        (Closed, 3)
    );
    assert!(!resolution.handover_pending);
    assert_eq!(resolution.share, world.stored(&share.share_id).await);
}

#[tokio::test]
async fn only_the_owner_sees_and_manages_a_share() {
    let world = World::new();
    let owner = caller(OWNER);
    let other = caller(OTHER);
    let share = world.shared("agt_a").await;
    let id = &share.share_id;
    let service = &world.service;
    world.agents.live("agt_x", OTHER);
    let not_found = Err(GuildShareError::NotFound);

    assert_eq!(service.get(&other, id).await, not_found);
    assert_eq!(service.cancel(&other, id, 1).await, not_found);
    assert_eq!(service.restore(&other, id, 1).await, not_found);
    assert_eq!(
        service.replace_agent(&other, id, 1, &agent("agt_x")).await,
        not_found
    );
    assert_eq!(service.list(&other, None, 10).await.unwrap(), vec![]);
    assert_eq!(
        service.create(&other, &agent("agt_a"), WORKSPACE).await,
        Err(GuildShareError::NotFound)
    );
    assert_eq!(
        service.replace_agent(&owner, id, 1, &agent("agt_x")).await,
        not_found
    );

    let unprivileged = Caller::new(SubjectId::new(OWNER), Authorization::none());
    let forbidden = Err(GuildShareError::Forbidden);
    assert_eq!(service.get(&unprivileged, id).await, forbidden);
    assert_eq!(service.cancel(&unprivileged, id, 1).await, forbidden);
    assert_eq!(
        service.list(&unprivileged, None, 10).await,
        Err(GuildShareError::Forbidden)
    );
    assert_eq!(
        service
            .create(&unprivileged, &agent("agt_a"), WORKSPACE)
            .await,
        Err(GuildShareError::Forbidden)
    );
    assert_eq!(world.stored(id).await, share);
    assert_eq!(service.list(&owner, None, 10).await.unwrap(), vec![share]);
}

#[tokio::test]
async fn disabled_admission_refuses_new_shares_and_keeps_existing_ones_manageable() {
    let world = World::new();
    let owner = caller(OWNER);
    let share = world.shared("agt_a").await;
    let id = &share.share_id;
    world.agents.live("agt_b", OWNER);
    let disabled = world.service(Arc::new(AvailableAccounts), false);

    assert_eq!(
        disabled.create(&owner, &agent("agt_b"), WORKSPACE).await,
        Err(GuildShareError::Disabled)
    );
    assert_eq!(
        disabled.replace_agent(&owner, id, 1, &agent("agt_b")).await,
        Err(GuildShareError::Disabled)
    );
    assert_eq!(disabled.get(&owner, id).await.unwrap(), share);
    assert_eq!(
        disabled.list(&owner, None, 10).await.unwrap(),
        vec![share.clone()]
    );
    assert_eq!(disabled.resolve(id).await.unwrap().unwrap().share, share);

    let cancelled = disabled.cancel(&owner, id, 1).await.unwrap();
    assert_eq!(cancelled.state, Cancelled);
    assert_eq!(
        disabled.restore(&owner, id, 2).await,
        Err(GuildShareError::Disabled)
    );
    assert_eq!(world.stored(id).await, cancelled);
}

#[tokio::test]
async fn an_account_being_erased_admits_no_share() {
    let world = World::new();
    let owner = caller(OWNER);
    let active = world.shared("agt_a").await;
    let cancelled = world.shared("agt_b").await;
    let cancelled = world
        .service
        .cancel(&owner, &cancelled.share_id, 1)
        .await
        .unwrap();
    world.agents.live("agt_c", OWNER);
    let erasing = world.service(Arc::new(Erasing), true);
    let refused = Err(GuildShareError::AccountDeletionInProgress);

    assert_eq!(
        erasing.create(&owner, &agent("agt_c"), WORKSPACE).await,
        Err(GuildShareError::AccountDeletionInProgress)
    );
    assert_eq!(
        erasing.restore(&owner, &cancelled.share_id, 2).await,
        refused
    );
    assert_eq!(
        erasing
            .replace_agent(&owner, &active.share_id, 1, &agent("agt_c"))
            .await,
        refused
    );
    assert_eq!(
        world
            .store
            .list(&owner.subject, None, 10)
            .await
            .unwrap()
            .len(),
        2
    );
    assert_eq!(world.stored(&active.share_id).await, active);
    assert_eq!(world.stored(&cancelled.share_id).await, cancelled);

    let withdrawn = erasing.cancel(&owner, &active.share_id, 1).await.unwrap();
    assert_eq!(withdrawn.state, Cancelled);
}

#[tokio::test]
async fn requests_are_validated_before_any_read() {
    let world = World::new();
    let owner = caller(OWNER);
    world.agents.live("agt_a", OWNER);
    for workspace in ["", "has space", &"w".repeat(129)] {
        assert!(matches!(
            world
                .service
                .create(&owner, &agent("agt_a"), workspace)
                .await,
            Err(GuildShareError::Invalid(_))
        ));
    }
    for limit in [0, 101] {
        assert!(matches!(
            world.service.list(&owner, None, limit).await,
            Err(GuildShareError::Invalid(_))
        ));
    }
    let missing = GuildShareId::generate();
    assert_eq!(world.service.resolve(&missing).await, Ok(None));
    assert_eq!(
        world.service.get(&owner, &missing).await,
        Err(GuildShareError::NotFound)
    );
}

#[test]
fn a_share_record_must_be_internally_consistent() {
    let share = GuildShare::new(
        SubjectId::new(OWNER),
        WORKSPACE.into(),
        agent("agt_a"),
        NOW.into(),
    );
    share.validate().unwrap();
    assert_eq!(share.previous_agent_id(), None);

    let broken: [fn(&mut GuildShare); 7] = [
        |share| share.share_id = GuildShareId("gsh_short".into()),
        |share| share.owner = SubjectId::new(""),
        |share| share.guild_workspace_id = "two words".into(),
        |share| share.agent_lineage.push(agent("agt_b")),
        |share| share.agent_lineage = vec![agent("agt_a"), agent("agt_b"), agent("agt_a")],
        |share| share.mapping_version = 0,
        |share| share.updated_at = "yesterday".into(),
    ];
    for change in broken {
        let mut changed = share.clone();
        change(&mut changed);
        assert!(matches!(
            changed.validate(),
            Err(GuildShareError::Invalid(_))
        ));
    }
}

#[test]
fn agent_facts_follow_the_agent_record() {
    let mut record =
        layer2_core::sandbox::command_test_support::retained_agent("agt_a", "conversation", 3);
    let quiet = AgentFacts::of(&record);
    assert_eq!(quiet.owner, record.owner);
    assert_eq!(
        (quiet.presence, quiet.turn_open),
        (AgentPresence::Present, false)
    );

    record.conversation.active_turn = Some(3);
    assert!(AgentFacts::of(&record).turn_open);
    record.conversation.active_turn = None;
    record.conversation.queued_messages =
        vec![QueuedAgentMessage::new(4, "next".into(), NOW.into()).unwrap()];
    assert!(AgentFacts::of(&record).turn_open);
    record.conversation.queued_messages.clear();
    for status in [AgentStatus::Working, AgentStatus::WaitingApproval] {
        record.status = status;
        assert!(AgentFacts::of(&record).turn_open);
    }

    for (status, presence) in [
        (AgentStatus::Starting, AgentPresence::Present),
        (AgentStatus::Paused, AgentPresence::Present),
        (AgentStatus::Stopped, AgentPresence::Present),
        (AgentStatus::Failed, AgentPresence::Present),
        (AgentStatus::Deleting, AgentPresence::Deleting),
        (AgentStatus::Deleted, AgentPresence::Deleted),
    ] {
        record.status = status;
        let facts = AgentFacts::of(&record);
        assert_eq!((facts.presence, facts.turn_open), (presence, false));
    }
}

#[tokio::test]
async fn a_missing_agent_record_reads_as_absent() {
    let agents = StoredAgents(Arc::new(InMemorySandboxStore::default()));
    assert_eq!(agents.facts(&agent("agt_missing")).await, Ok(None));
}

#[test]
fn every_refusal_has_its_own_code() {
    let errors = [
        GuildShareError::Forbidden,
        GuildShareError::Disabled,
        GuildShareError::AccountDeletionInProgress,
        GuildShareError::NotFound,
        GuildShareError::Invalid("invalid"),
        GuildShareError::VersionConflict,
        GuildShareError::StateConflict,
        GuildShareError::Closed,
        GuildShareError::AgentSuperseded,
        GuildShareError::AgentAlreadyShared,
        GuildShareError::SuccessorInLineage,
        GuildShareError::LineageFull,
        GuildShareError::HandoverPending,
        GuildShareError::Unavailable,
    ];
    let codes: BTreeSet<_> = errors.iter().map(GuildShareError::code).collect();
    assert_eq!(codes.len(), errors.len());
}

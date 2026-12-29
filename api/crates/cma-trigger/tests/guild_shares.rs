use async_trait::async_trait;
use cma_trigger::guild_shares::{
    launch::{
        GuildLaunchError, GuildLaunchGrantRequest, GuildLaunchGrantService, GuildLaunchPolicy,
    },
    AgentFacts, AgentPresence, GuildShareAgents, GuildShareError, GuildShareService,
    GuildShareState, GuildShareStore,
};
use layer2_core::{
    account_deletion::AvailableAccounts,
    account_presence::KnownAccounts,
    guild_shares::{
        launch::{InMemoryGuildLaunchGrantStore, InMemoryGuildLaunchUseStore},
        InMemoryGuildShareStore,
    },
    AgentId, Authorization, Caller, Capability, SubjectId,
};
use std::{
    num::NonZeroU32,
    sync::{Arc, Mutex},
};

struct Agents(Mutex<AgentFacts>);

#[async_trait]
impl GuildShareAgents for Agents {
    async fn facts(&self, id: &AgentId) -> Result<Option<AgentFacts>, GuildShareError> {
        Ok((id.as_str() == "agt_guild").then(|| self.0.lock().unwrap().clone()))
    }
}

fn caller(owner: &str) -> Caller {
    Caller::new(
        SubjectId::new(owner),
        Authorization::new([Capability::UseOwnSandboxes]),
    )
}

fn agents() -> Arc<Agents> {
    Arc::new(Agents(Mutex::new(AgentFacts {
        owner: SubjectId::new("owner-a"),
        presence: AgentPresence::Present,
        turn_open: false,
        turn_running: false,
        awaiting_approval: None,
    })))
}

#[tokio::test]
async fn guild_share_checks_the_owner_then_the_terminal_state_and_version() {
    let agents = agents();
    let store = Arc::new(InMemoryGuildShareStore::default());
    let shares = GuildShareService::new(
        store.clone(),
        agents.clone(),
        Arc::new(AvailableAccounts),
        true,
    );
    let agent = AgentId("agt_guild".into());
    let owner = caller("owner-a");
    let foreign = caller("owner-b");

    let refused = shares
        .create(&foreign, &agent, "gws_alpha")
        .await
        .unwrap_err();
    assert_eq!(refused.code(), "guild_share_not_found");
    assert!(store
        .list(&foreign.subject, None, 100)
        .await
        .unwrap()
        .is_empty());

    let (share, created) = shares.create(&owner, &agent, "gws_alpha").await.unwrap();
    assert!(created);
    assert_eq!(
        (share.state, share.mapping_version),
        (GuildShareState::Active, 1)
    );
    assert_eq!(
        shares
            .cancel(&foreign, &share.share_id, 0)
            .await
            .unwrap_err()
            .code(),
        "guild_share_not_found"
    );
    assert_eq!(
        shares
            .cancel(&owner, &share.share_id, 0)
            .await
            .unwrap_err()
            .code(),
        "guild_share_version_conflict"
    );

    agents.0.lock().unwrap().presence = AgentPresence::Deleted;
    assert_eq!(
        shares
            .cancel(&owner, &share.share_id, 0)
            .await
            .unwrap_err()
            .code(),
        "guild_share_closed"
    );
    let stored = store.get(&share.share_id).await.unwrap().unwrap();
    assert_eq!(
        (stored.state, stored.mapping_version),
        (GuildShareState::Closed, 2)
    );
}

#[tokio::test]
async fn guild_grant_replay_survives_a_disabled_switch_and_new_keys_do_not() {
    let shares = Arc::new(GuildShareService::new(
        Arc::new(InMemoryGuildShareStore::default()),
        agents(),
        Arc::new(AvailableAccounts),
        true,
    ));
    let owner = caller("owner-a");
    let (share, _) = shares
        .create(&owner, &AgentId("agt_guild".into()), "gws_alpha")
        .await
        .unwrap();
    let store = Arc::new(InMemoryGuildLaunchGrantStore::default());
    store.set_now("2026-12-23T10:00:00Z");
    let uses = Arc::new(InMemoryGuildLaunchUseStore::default());
    let presence = Arc::new(KnownAccounts::default());
    let service = |policy| {
        GuildLaunchGrantService::new(
            shares.clone(),
            store.clone(),
            uses.clone(),
            Arc::new(AvailableAccounts),
            presence.clone(),
            policy,
        )
    };
    let enabled = service(GuildLaunchPolicy {
        enabled: true,
        daily_limit: NonZeroU32::new(5),
        total_limit: NonZeroU32::new(20),
    });
    let request = GuildLaunchGrantRequest {
        expected_version: 1,
        access: "owner".into(),
        expires_at: "2026-12-30T10:00:00Z".into(),
    };
    let (grant, created) = enabled
        .grant(&owner, &share.share_id, &request, "request-1")
        .await
        .unwrap();
    assert!(created);
    assert_eq!(grant.grant.owner.as_str(), "owner-a");
    assert_eq!(grant.grant.guild_workspace_id, "gws_alpha");
    assert_eq!(grant.grant.mapping_version, 1);
    assert_eq!(grant.grant.access.as_str(), "owner");
    assert_eq!(grant.grant.expires_at, "2026-12-30T10:00:00Z");
    assert_eq!((grant.usage.used_today, grant.usage.used_total), (0, 0));

    let disabled = service(GuildLaunchPolicy::default());
    let (replayed, created) = disabled
        .grant(&owner, &share.share_id, &request, "request-1")
        .await
        .unwrap();
    assert!(!created);
    assert_eq!(replayed.grant, grant.grant);
    assert_eq!(
        disabled
            .grant(&owner, &share.share_id, &request, "request-2")
            .await,
        Err(GuildLaunchError::Disabled)
    );

    let incomplete = service(GuildLaunchPolicy {
        enabled: true,
        daily_limit: NonZeroU32::new(5),
        total_limit: None,
    });
    assert_eq!(
        incomplete
            .grant(&owner, &share.share_id, &request, "request-2")
            .await,
        Err(GuildLaunchError::LimitsUnconfigured)
    );
}

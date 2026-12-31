use super::Instant;
use super::*;
use crate::guild_shares::{test_support::*, GuildShare, GuildShareId, GuildShareState};
use futures_util::future::join_all;
use layer2_core::{
    account_deletion::{AccountStanding, AvailableAccounts},
    account_presence::KnownAccounts,
    authz::Authorization,
    Caller, SubjectId,
};
use std::{
    collections::BTreeSet,
    num::NonZeroU32,
    sync::{Arc, Mutex},
};
use GuildLaunchEndReason::{Expired, Revoked, ShareChanged};
use GuildLaunchGrantState::{Active, Ended};

const NOW: &str = "2026-12-23T10:00:00Z";
const LATER: &str = "2026-12-23T11:00:00Z";
const LATEST: &str = "2026-12-23T12:00:00Z";
const IN_A_WEEK: &str = "2026-12-30T10:00:00Z";

fn policy() -> GuildLaunchPolicy {
    GuildLaunchPolicy {
        enabled: true,
        daily_limit: NonZeroU32::new(5),
        total_limit: NonZeroU32::new(20),
    }
}

fn request(expected_version: u64, expires_at: &str) -> GuildLaunchGrantRequest {
    GuildLaunchGrantRequest {
        expected_version,
        access: "owner".into(),
        expires_at: expires_at.into(),
    }
}

/// Yields before each write so that concurrent callers interleave between
/// their read and their write. `arriving` is stored just before the active
/// grant is first read, as if another request had written it by then. `pause`
/// holds the first clock read: its caller has read the share and no grant yet.
struct Interleaved {
    inner: Arc<InMemoryGuildLaunchGrantStore>,
    arriving: Mutex<Option<GuildLaunchGrant>>,
    pause: Mutex<Option<Arc<Pause>>>,
}

#[derive(Default)]
struct Pause {
    reached: tokio::sync::Notify,
    release: tokio::sync::Notify,
}

#[async_trait::async_trait]
impl GuildLaunchGrantStore for Interleaved {
    async fn now(&self) -> Result<String, GuildShareError> {
        let pause = self.pause.lock().unwrap().take();
        if let Some(pause) = pause {
            pause.reached.notify_one();
            pause.release.notified().await;
        }
        self.inner.now().await
    }
    async fn insert(
        &self,
        grant: &GuildLaunchGrant,
    ) -> Result<GuildLaunchGrantInsert, GuildShareError> {
        tokio::task::yield_now().await;
        self.inner.insert(grant).await
    }
    async fn get(
        &self,
        id: &GuildLaunchGrantId,
    ) -> Result<Option<GuildLaunchGrant>, GuildShareError> {
        self.inner.get(id).await
    }
    async fn for_key(
        &self,
        share: &GuildShareId,
        key_sha256: &str,
    ) -> Result<Option<GuildLaunchGrant>, GuildShareError> {
        self.inner.for_key(share, key_sha256).await
    }
    async fn active(
        &self,
        share: &GuildShareId,
    ) -> Result<Option<GuildLaunchGrant>, GuildShareError> {
        let arriving = self.arriving.lock().unwrap().take();
        if let Some(grant) = arriving {
            self.inner.insert(&grant).await?;
        }
        self.inner.active(share).await
    }
    async fn list(
        &self,
        share: &GuildShareId,
        after: Option<&GuildLaunchGrant>,
        limit: usize,
    ) -> Result<Vec<GuildLaunchGrant>, GuildShareError> {
        self.inner.list(share, after, limit).await
    }
    async fn end(
        &self,
        id: &GuildLaunchGrantId,
        reason: GuildLaunchEndReason,
    ) -> Result<Option<GuildLaunchGrant>, GuildShareError> {
        tokio::task::yield_now().await;
        self.inner.end(id, reason).await
    }
    async fn end_for_owner(
        &self,
        owner: &SubjectId,
        until: &str,
    ) -> Result<usize, GuildShareError> {
        self.inner.end_for_owner(owner, until).await
    }
    async fn end_if_given_by(
        &self,
        id: &GuildLaunchGrantId,
        until: &str,
    ) -> Result<bool, GuildShareError> {
        self.inner.end_if_given_by(id, until).await
    }
}

struct Launch {
    world: World,
    grants: Arc<InMemoryGuildLaunchGrantStore>,
    /// What the source of identities says of people when the service asks.
    accounts: Arc<KnownAccounts>,
    service: GuildLaunchGrantService,
}

impl Launch {
    fn new() -> Self {
        let world = World::new();
        let grants = Arc::new(InMemoryGuildLaunchGrantStore::default());
        grants.set_now(NOW);
        let accounts = Arc::new(KnownAccounts::default());
        let standing = Arc::new(AvailableAccounts);
        let service = serving(&world, &grants, policy(), standing, accounts.clone());
        Self {
            world,
            grants,
            accounts,
            service,
        }
    }

    /// A service over the same records with other settings.
    fn with(
        &self,
        policy: GuildLaunchPolicy,
        standing: Arc<dyn AccountStanding>,
    ) -> GuildLaunchGrantService {
        let accounts = self.accounts.clone();
        serving(&self.world, &self.grants, policy, standing, accounts)
    }

    async fn granted(&self, share: &GuildShare, key: &str) -> GuildLaunchGrant {
        let (view, created) = self
            .service
            .grant(
                &caller(OWNER),
                &share.share_id,
                &request(share.mapping_version, IN_A_WEEK),
                key,
            )
            .await
            .unwrap();
        assert!(created);
        view.grant
    }

    async fn all(&self, share: &GuildShareId) -> Vec<GuildLaunchGrant> {
        self.service
            .list(&caller(OWNER), share, None, 100)
            .await
            .unwrap()
            .into_iter()
            .map(|view| view.grant)
            .collect()
    }

    async fn stored(&self, share: &GuildShareId) -> Vec<GuildLaunchGrant> {
        self.grants.list(share, None, 100).await.unwrap()
    }

    /// A service whose next request stops once it has read its share.
    fn paused(&self) -> (GuildLaunchGrantService, Arc<Pause>) {
        let pause = Arc::new(Pause::default());
        let store = Interleaved {
            inner: self.grants.clone(),
            arriving: Mutex::default(),
            pause: Mutex::new(Some(pause.clone())),
        };
        let standing = Arc::new(AvailableAccounts);
        let accounts = self.accounts.clone();
        let service = over(&self.world, store, policy(), standing, accounts);
        (service, pause)
    }

    /// Cancels and restores a share at version 1, then grants it anew.
    async fn regranted(&self, share: &GuildShare) -> GuildLaunchGrant {
        let (owner, shares) = (caller(OWNER), &self.world.service);
        shares.cancel(&owner, &share.share_id, 1).await.unwrap();
        let restored = shares.restore(&owner, &share.share_id, 2).await.unwrap();
        self.granted(&restored, "key-new").await
    }
}

fn serving(
    world: &World,
    grants: &Arc<InMemoryGuildLaunchGrantStore>,
    policy: GuildLaunchPolicy,
    standing: Arc<dyn AccountStanding>,
    accounts: Arc<KnownAccounts>,
) -> GuildLaunchGrantService {
    let store = Interleaved {
        inner: grants.clone(),
        arriving: Mutex::default(),
        pause: Mutex::default(),
    };
    over(world, store, policy, standing, accounts)
}

fn over(
    world: &World,
    store: Interleaved,
    policy: GuildLaunchPolicy,
    standing: Arc<dyn AccountStanding>,
    accounts: Arc<KnownAccounts>,
) -> GuildLaunchGrantService {
    GuildLaunchGrantService::new(
        Arc::new(world.service(Arc::new(AvailableAccounts), true)),
        Arc::new(store),
        Arc::new(InMemoryGuildLaunchUseStore::default()),
        standing,
        accounts,
        policy,
    )
}

async fn usage(service: &GuildLaunchGrantService, share: &GuildShareId) -> GuildLaunchUsage {
    let mut page = service.list(&caller(OWNER), share, None, 1).await.unwrap();
    page.remove(0).usage
}

fn ended(grant: &GuildLaunchGrant, reason: GuildLaunchEndReason, at: &str) -> GuildLaunchGrant {
    let ended = grant.ended(reason, at.into());
    assert_eq!(ended.state, Ended);
    assert_eq!(
        ended.end.as_ref().unwrap().phase,
        GuildLaunchEndPhase::Stopping
    );
    ended
}

#[tokio::test]
async fn a_grant_binds_the_share_as_the_owner_decided_on_it() {
    let launch = Launch::new();
    let share = launch.world.shared("agt_a").await;
    let owner = caller(OWNER);

    let grant = launch.granted(&share, "key-1").await;
    assert!(grant.grant_id.as_str().starts_with("ggr_"));
    assert_eq!(grant.validate(), Ok(()));
    assert_eq!(
        (
            grant.owner.as_str(),
            grant.guild_workspace_id.as_str(),
            &grant.share_id,
            grant.agent_id.as_str(),
            grant.mapping_version,
        ),
        (OWNER, WORKSPACE, &share.share_id, "agt_a", 1)
    );
    assert_eq!(
        (grant.access, grant.state),
        (GuildLaunchAccess::Owner, Active)
    );
    assert_eq!(grant.end, None);
    assert_eq!(
        (grant.granted_at.as_str(), grant.expires_at.as_str()),
        (NOW, IN_A_WEEK)
    );
    assert_eq!(
        (grant.used_total, grant.used_today, grant.admission_fence),
        (0, 0, 0)
    );
    assert_eq!(grant.usage_day, "2026-12-23");
    // The source of identities named no time the owner was disabled.
    assert_eq!(grant.owner_last_disabled_ms, None);
    assert!(grant.covers(&share));

    // The same request key returns the same grant, whatever else it says.
    for body in [request(1, IN_A_WEEK), request(9, LATER)] {
        let (again, created) = launch
            .service
            .grant(&owner, &share.share_id, &body, "key-1")
            .await
            .unwrap();
        assert_eq!((again.grant, created), (grant.clone(), false));
    }
    // A share holds one active grant at a time.
    assert_eq!(
        launch
            .service
            .grant(&owner, &share.share_id, &request(1, IN_A_WEEK), "key-2")
            .await,
        Err(GuildLaunchError::GrantActive)
    );
    assert_eq!(launch.stored(&share.share_id).await, vec![grant]);
}

#[tokio::test]
async fn a_refused_grant_writes_nothing() {
    let launch = Launch::new();
    let share = launch.world.shared("agt_a").await;
    let id = &share.share_id;
    let owner = caller(OWNER);
    let invalid = |error: Result<_, GuildLaunchError>| {
        assert_eq!(
            error
                .map(|_: (GuildLaunchGrantView, bool)| ())
                .unwrap_err()
                .code(),
            "guild_launch_grant_invalid"
        )
    };

    // Thirty days is the longest a grant may last.
    for expires_at in [
        "2027-01-22T10:00:01Z",
        "2027-12-23T10:00:00Z",
        NOW,
        "2026-12-23T09:59:59Z",
        "2026-12-30",
        "2026-12-30T10:00:00+08:00",
        "",
    ] {
        invalid(
            launch
                .service
                .grant(&owner, id, &request(1, expires_at), "key")
                .await,
        );
    }
    for access in ["member", "admin", "Owner", ""] {
        let mut body = request(1, IN_A_WEEK);
        body.access = access.into();
        invalid(launch.service.grant(&owner, id, &body, "key").await);
    }
    for key in ["", &"k".repeat(256)] {
        invalid(
            launch
                .service
                .grant(&owner, id, &request(1, IN_A_WEEK), key)
                .await,
        );
    }

    let available: Arc<dyn AccountStanding> = Arc::new(AvailableAccounts);
    let off = GuildLaunchPolicy {
        enabled: false,
        ..policy()
    };
    let no_daily = GuildLaunchPolicy {
        daily_limit: None,
        ..policy()
    };
    let no_total = GuildLaunchPolicy {
        total_limit: None,
        ..policy()
    };
    for (service, expected) in [
        (
            launch.with(off, available.clone()),
            GuildLaunchError::Disabled,
        ),
        (
            launch.with(GuildLaunchPolicy::default(), available.clone()),
            GuildLaunchError::Disabled,
        ),
        (
            launch.with(no_daily, available.clone()),
            GuildLaunchError::LimitsUnconfigured,
        ),
        (
            launch.with(no_total, available.clone()),
            GuildLaunchError::LimitsUnconfigured,
        ),
        (
            launch.with(policy(), Arc::new(Erasing)),
            GuildShareError::AccountDeletionInProgress.into(),
        ),
    ] {
        assert_eq!(
            service
                .grant(&owner, id, &request(1, IN_A_WEEK), "key")
                .await,
            Err(expected)
        );
    }

    let grant = |caller: Caller, id: GuildShareId, version: u64| {
        let service = &launch.service;
        async move {
            service
                .grant(&caller, &id, &request(version, IN_A_WEEK), "key")
                .await
        }
    };
    let powerless = Caller::new(SubjectId::new(OWNER), Authorization::new([]));
    assert_eq!(
        grant(powerless, id.clone(), 1).await,
        Err(GuildShareError::Forbidden.into())
    );
    // Another owner's share and a share that does not exist read alike.
    assert_eq!(
        grant(caller(OTHER), id.clone(), 1).await,
        Err(GuildShareError::NotFound.into())
    );
    assert_eq!(
        grant(owner.clone(), GuildShareId::generate(), 1).await,
        Err(GuildShareError::NotFound.into())
    );
    assert_eq!(
        grant(owner.clone(), id.clone(), 2).await,
        Err(GuildShareError::VersionConflict.into())
    );
    assert_eq!(launch.stored(id).await, vec![]);

    // Exactly thirty days is allowed.
    let (longest, created) = launch
        .service
        .grant(&owner, id, &request(1, "2027-01-22T10:00:00Z"), "key")
        .await
        .unwrap();
    assert!(created);
    assert_eq!(longest.grant.validate(), Ok(()));
}

#[tokio::test]
async fn a_grant_waits_for_the_source_of_identities_and_keeps_what_it_said() {
    const DISABLED_MS: i64 = 1_798_128_000_123;
    let launch = Launch::new();
    let share = launch.world.shared("agt_a").await;
    let (id, owner) = (&share.share_id, caller(OWNER));
    let person = SubjectId::new(OWNER);
    let ask = |version: u64| {
        let (service, owner) = (&launch.service, owner.clone());
        async move {
            let body = request(version, IN_A_WEEK);
            service.grant(&owner, id, &body, "key-1").await
        }
    };

    // No answer gives no grant, and neither does an owner who cannot sign
    // in. Nothing is written for either.
    launch.accounts.fall_silent(true);
    assert_eq!(
        ask(1).await.map(|_| ()),
        Err(GuildShareError::Unavailable.into())
    );
    launch.accounts.fall_silent(false);
    launch.accounts.set_present(&person, false);
    assert_eq!(
        ask(1).await.map(|_| ()),
        Err(GuildShareError::Forbidden.into())
    );
    assert_eq!(launch.stored(id).await, vec![]);

    // Nobody is asked about for a request that is refused anyway.
    assert_eq!(launch.accounts.asked().len(), 2);
    assert_eq!(
        ask(2).await.map(|_| ()),
        Err(GuildShareError::VersionConflict.into())
    );
    assert_eq!(launch.accounts.asked().len(), 2);

    // The owner is back, and the source names when they were disabled:
    // that time is kept with the grant, asked for before it is written.
    launch.accounts.set_present(&person, true);
    launch
        .accounts
        .set_last_disabled(&person, Some(DISABLED_MS));
    let (view, created) = ask(1).await.unwrap();
    assert!(created);
    assert_eq!(view.grant.owner_last_disabled_ms, Some(DISABLED_MS));
    assert_eq!(launch.stored(id).await, vec![view.grant.clone()]);
    assert_eq!(launch.accounts.asked(), vec![vec![person.clone()]; 3]);

    // A repeat returns that grant as it was given. Nobody is asked again.
    launch.accounts.fall_silent(true);
    let (again, created) = ask(1).await.unwrap();
    assert_eq!((again.grant, created), (view.grant, false));
    assert_eq!(launch.accounts.asked().len(), 3);
}

#[tokio::test]
async fn any_change_to_the_share_ends_its_grant_for_good() {
    let launch = Launch::new();
    let owner = caller(OWNER);
    let share = launch.world.shared("agt_a").await;
    let id = &share.share_id;
    let shares = &launch.world.service;
    let regrant = |version: u64, key: &'static str| {
        let (service, owner, id) = (&launch.service, owner.clone(), id.clone());
        async move {
            service
                .grant(&owner, &id, &request(version, IN_A_WEEK), key)
                .await
        }
    };

    // Cancelling.
    let first = launch.granted(&share, "key-1").await;
    let cancelled = shares.cancel(&owner, id, 1).await.unwrap();
    assert!(!first.covers(&cancelled));
    launch.grants.set_now(LATER);
    let first = ended(&first, ShareChanged, LATER);
    assert_eq!(launch.all(id).await, vec![first.clone()]);
    assert_eq!(
        regrant(2, "key-2").await,
        Err(GuildShareError::StateConflict.into())
    );

    // Restoring does not bring the old grant back; the owner decides anew.
    let restored = shares.restore(&owner, id, 2).await.unwrap();
    assert_eq!(regrant(2, "key-1").await.unwrap(), {
        let view = launch
            .service
            .list(&owner, id, None, 1)
            .await
            .unwrap()
            .remove(0);
        (view, false)
    });
    assert_eq!(launch.all(id).await, vec![first.clone()]);
    let second = launch.granted(&restored, "key-2").await;
    assert_ne!(second.grant_id, first.grant_id);
    assert_eq!(second.mapping_version, 3);

    // Replacing the Agent.
    launch.world.agents.live("agt_b", OWNER);
    let replaced = shares
        .replace_agent(&owner, id, 3, &agent("agt_b"))
        .await
        .unwrap();
    let second = ended(&second, ShareChanged, LATER);
    assert_eq!(launch.all(id).await, vec![second.clone(), first.clone()]);
    // Grants given within one second order by id, so this one is given later.
    launch.grants.set_now(LATEST);
    let third = launch.granted(&replaced, "key-3").await;
    assert_eq!(
        (third.agent_id.as_str(), third.mapping_version),
        ("agt_b", 4)
    );

    // Deleting the Agent closes the share, and with it the grant.
    launch.world.agents.erase("agt_b");
    let third = ended(&third, ShareChanged, LATEST);
    assert_eq!(launch.all(id).await, vec![third.clone(), second, first]);
    assert_eq!(launch.world.stored(id).await.state, GuildShareState::Closed);
    assert_eq!(
        regrant(5, "key-4").await,
        Err(GuildShareError::Closed.into())
    );
    // Its request key still reads the ended grant.
    let (replayed, created) = regrant(5, "key-3").await.unwrap();
    assert_eq!((replayed.grant, created), (third, false));
}

#[tokio::test]
async fn a_share_read_before_a_grant_was_given_cannot_end_it() {
    let launch = Launch::new();
    let owner = caller(OWNER);

    // A listing reads its share, and only then is the share cancelled,
    // restored and granted anew. The newer grant is read back as it stands.
    let share = launch.world.shared("agt_a").await;
    let id = &share.share_id;
    let (service, pause) = launch.paused();
    let (page, newer) = tokio::join!(service.list(&owner, id, None, 10), async {
        pause.reached.notified().await;
        let newer = launch.regranted(&share).await;
        pause.release.notify_one();
        newer
    });
    assert_eq!((newer.mapping_version, newer.state), (3, Active));
    let page: Vec<_> = page.unwrap().into_iter().map(|view| view.grant).collect();
    assert_eq!(page, vec![newer.clone()]);
    assert_eq!(launch.stored(id).await, vec![newer]);

    // A decision made on that old read is refused; it does not end the newer
    // grant and take its place.
    let share = launch.world.shared("agt_b").await;
    let id = &share.share_id;
    let (service, pause) = launch.paused();
    let decision = request(1, IN_A_WEEK);
    let late = service.grant(&owner, id, &decision, "key-late");
    let (late, newer) = tokio::join!(late, async {
        pause.reached.notified().await;
        let newer = launch.regranted(&share).await;
        pause.release.notify_one();
        newer
    });
    assert_eq!(late, Err(GuildLaunchError::GrantActive));
    assert_eq!(launch.stored(id).await, vec![newer]);

    // Read again, the share may have moved past the newer grant too. That
    // grant is ended as before.
    let share = launch.world.shared("agt_c").await;
    let id = &share.share_id;
    let (service, pause) = launch.paused();
    let (page, newer) = tokio::join!(service.list(&owner, id, None, 10), async {
        pause.reached.notified().await;
        let newer = launch.regranted(&share).await;
        launch.world.service.cancel(&owner, id, 3).await.unwrap();
        pause.release.notify_one();
        newer
    });
    let newer = ended(&newer, ShareChanged, NOW);
    let page: Vec<_> = page.unwrap().into_iter().map(|view| view.grant).collect();
    assert_eq!(page, vec![newer.clone()]);
    assert_eq!(launch.stored(id).await, vec![newer]);
}

#[tokio::test]
async fn a_grant_expires_on_the_store_clock_alone() {
    let launch = Launch::new();
    let owner = caller(OWNER);
    let share = launch.world.shared("agt_a").await;
    let id = &share.share_id;
    let (view, _) = launch
        .service
        .grant(&owner, id, &request(1, LATER), "key-1")
        .await
        .unwrap();
    let grant = view.grant;

    launch.grants.set_now("2026-12-23T10:59:59Z");
    assert_eq!(
        launch.grants.end(&grant.grant_id, Expired).await.unwrap(),
        Some(grant.clone())
    );
    assert_eq!(launch.all(id).await, vec![grant.clone()]);
    assert_eq!(
        launch
            .service
            .grant(&owner, id, &request(1, IN_A_WEEK), "key-2")
            .await,
        Err(GuildLaunchError::GrantActive)
    );

    // No background work is needed: the next read or grant ends it.
    launch.grants.set_now(LATER);
    let (next, created) = launch
        .service
        .grant(&owner, id, &request(1, IN_A_WEEK), "key-2")
        .await
        .unwrap();
    assert!(created);
    let expired = ended(&grant, Expired, LATER);
    assert_eq!(
        launch.all(id).await,
        vec![next.grant.clone(), expired.clone()]
    );
    let (replayed, created) = launch
        .service
        .grant(&owner, id, &request(1, IN_A_WEEK), "key-1")
        .await
        .unwrap();
    assert_eq!((replayed.grant, created), (expired, false));

    // Revoking a grant that has already expired reads it as expired.
    launch.grants.set_now("2026-12-31T00:00:00Z");
    let late = launch
        .service
        .revoke(&owner, id, &next.grant.grant_id)
        .await
        .unwrap();
    assert_eq!(late.grant.end.unwrap().reason, Expired);
}

#[tokio::test]
async fn revoking_needs_nothing_but_ownership_and_happens_once() {
    let launch = Launch::new();
    let owner = caller(OWNER);
    let share = launch.world.shared("agt_a").await;
    let other = launch.world.shared("agt_b").await;
    let id = &share.share_id;
    let grant = launch.granted(&share, "key-1").await;
    let elsewhere = launch.granted(&other, "key-1").await;
    assert_ne!(grant.grant_id, elsewhere.grant_id);

    // Neither the switch nor the limits nor the account's standing matter.
    let closed = launch.with(GuildLaunchPolicy::default(), Arc::new(Erasing));
    for (caller, share, grant, expected) in [
        (
            caller(OTHER),
            id,
            &grant.grant_id,
            GuildShareError::NotFound.into(),
        ),
        (
            owner.clone(),
            id,
            &elsewhere.grant_id,
            GuildLaunchError::GrantNotFound,
        ),
        (
            owner.clone(),
            id,
            &GuildLaunchGrantId::generate(),
            GuildLaunchError::GrantNotFound,
        ),
    ] {
        assert_eq!(closed.revoke(&caller, share, grant).await, Err(expected));
    }
    assert_eq!(launch.stored(id).await, vec![grant.clone()]);

    launch.grants.set_now(LATER);
    let revoked = closed.revoke(&owner, id, &grant.grant_id).await.unwrap();
    assert_eq!(revoked.grant, ended(&grant, Revoked, LATER));
    assert_eq!(
        (revoked.usage.daily_limit, revoked.usage.total_limit),
        (None, None)
    );
    launch.grants.set_now("2026-12-23T12:00:00Z");
    let again = closed.revoke(&owner, id, &grant.grant_id).await.unwrap();
    assert_eq!(again.grant, revoked.grant);

    // The other share's grant is untouched, and a new decision gets a new id.
    assert_eq!(launch.stored(&other.share_id).await, vec![elsewhere]);
    let next = launch.granted(&share, "key-2").await;
    assert_eq!(launch.all(id).await, vec![next, revoked.grant]);
}

#[tokio::test]
async fn counts_are_read_on_the_utc_day_of_the_store_clock() {
    let launch = Launch::new();
    let share = launch.world.shared("agt_a").await;
    let now = Instant::parse(NOW.into()).unwrap();
    let digest = "a".repeat(64);
    let mut grant = GuildLaunchGrant::new(&share, digest, &now, "2027-01-22T10:00:00Z").unwrap();
    (grant.used_total, grant.used_today) = (7, 3);
    assert_eq!(
        launch.grants.insert(&grant).await,
        Ok(GuildLaunchGrantInsert::Inserted)
    );
    let read = |used_today, usage_day: &str, resets_at: &str| GuildLaunchUsage {
        daily_limit: Some(5),
        total_limit: Some(20),
        used_today,
        used_total: 7,
        usage_day: usage_day.into(),
        resets_at: resets_at.into(),
    };

    for (clock, expected) in [
        (NOW, read(3, "2026-12-23", "2026-12-24T00:00:00Z")),
        (
            "2026-12-23T23:59:59Z",
            read(3, "2026-12-23", "2026-12-24T00:00:00Z"),
        ),
        // The count returns to zero at 00:00 UTC without any write.
        (
            "2026-12-24T00:00:00Z",
            read(0, "2026-12-24", "2026-12-25T00:00:00Z"),
        ),
        (
            "2026-12-31T23:00:00Z",
            read(0, "2026-12-31", "2027-01-01T00:00:00Z"),
        ),
    ] {
        launch.grants.set_now(clock);
        assert_eq!(
            usage(&launch.service, &share.share_id).await,
            expected,
            "{clock}"
        );
    }
    assert_eq!(launch.stored(&share.share_id).await, vec![grant]);

    // Limits are the current settings, absent when not configured.
    let unconfigured = launch.with(GuildLaunchPolicy::default(), Arc::new(AvailableAccounts));
    let usage = usage(&unconfigured, &share.share_id).await;
    assert_eq!((usage.daily_limit, usage.total_limit), (None, None));
}

#[tokio::test]
async fn an_owner_pages_through_their_grants_newest_first() {
    let launch = Launch::new();
    let owner = caller(OWNER);
    let share = launch.world.shared("agt_a").await;
    let other = launch.world.shared("agt_b").await;
    let id = &share.share_id;
    let mut grants = Vec::new();
    // The last two are given within one second and order by id.
    for (clock, key) in [(NOW, "key-1"), (LATER, "key-2"), (LATER, "key-3")] {
        launch.grants.set_now(clock);
        let grant = launch.granted(&share, key).await;
        let revoked = launch
            .service
            .revoke(&owner, id, &grant.grant_id)
            .await
            .unwrap();
        grants.push(revoked.grant);
    }
    grants.sort_by(|left, right| {
        (&right.granted_at, &right.grant_id).cmp(&(&left.granted_at, &left.grant_id))
    });
    assert_eq!(grants[2].granted_at, NOW);
    let elsewhere = launch.granted(&other, "key-1").await;

    let page = |after: Option<GuildLaunchGrantId>, limit: usize| {
        let (service, owner, id) = (&launch.service, owner.clone(), id.clone());
        async move {
            service
                .list(&owner, &id, after.as_ref(), limit)
                .await
                .map(|views| views.into_iter().map(|view| view.grant).collect::<Vec<_>>())
        }
    };
    let first = page(None, 2).await.unwrap();
    assert_eq!(first, grants[..2]);
    assert_eq!(
        page(Some(first[1].grant_id.clone()), 2).await.unwrap(),
        grants[2..]
    );
    assert_eq!(
        page(Some(grants[2].grant_id.clone()), 2).await.unwrap(),
        vec![]
    );
    for limit in [0, 101] {
        assert_eq!(
            page(None, limit).await.unwrap_err().code(),
            "guild_share_invalid"
        );
    }
    for cursor in [elsewhere.grant_id.clone(), GuildLaunchGrantId::generate()] {
        assert_eq!(
            page(Some(cursor), 2).await,
            Err(GuildShareError::Invalid("unknown cursor").into())
        );
    }
    assert_eq!(
        launch.service.list(&caller(OTHER), id, None, 2).await,
        Err(GuildShareError::NotFound.into())
    );
}

#[tokio::test]
async fn concurrent_requests_settle_on_one_grant() {
    let launch = Launch::new();
    let owner = caller(OWNER);
    let share = launch.world.shared("agt_a").await;
    let other = launch.world.shared("agt_b").await;
    let body = request(1, IN_A_WEEK);

    // The same decision sent many times is one grant.
    let same = join_all((0..16).map(|_| {
        launch
            .service
            .grant(&owner, &share.share_id, &body, "key-1")
    }))
    .await;
    let same: Vec<_> = same.into_iter().map(Result::unwrap).collect();
    assert_eq!(same.iter().filter(|(_, created)| *created).count(), 1);
    let ids: BTreeSet<_> = same.iter().map(|(view, _)| &view.grant.grant_id).collect();
    assert_eq!(ids.len(), 1);
    assert_eq!(launch.stored(&share.share_id).await.len(), 1);

    // A repeat that finds its own first attempt already stored gets that
    // grant back. A different decision arriving the same way is refused.
    for (key, expected) in [
        ("key-9", Ok(false)),
        ("key-8", Err(GuildLaunchError::GrantActive)),
    ] {
        let late = launch.world.shared(&format!("agt_{key}")).await;
        let first = GuildLaunchGrant::new(
            &late,
            layer2_core::document_artifacts::digest(b"key-9"),
            &Instant::parse(NOW.into()).unwrap(),
            IN_A_WEEK,
        )
        .unwrap();
        let store = Interleaved {
            inner: launch.grants.clone(),
            arriving: Mutex::new(Some(first.clone())),
            pause: Mutex::default(),
        };
        let (standing, accounts) = (Arc::new(AvailableAccounts), launch.accounts.clone());
        let service = over(&launch.world, store, policy(), standing, accounts);
        let outcome = service.grant(&owner, &late.share_id, &body, key).await;
        assert_eq!(
            outcome.map(|(view, created)| {
                assert_eq!(view.grant, first);
                created
            }),
            expected
        );
        assert_eq!(launch.stored(&late.share_id).await, vec![first]);
    }

    // Different decisions for one share: one wins, the rest are refused.
    let keys: Vec<_> = (0..16).map(|index| format!("key-{index}")).collect();
    let distinct = join_all(
        keys.iter()
            .map(|key| launch.service.grant(&owner, &other.share_id, &body, key)),
    )
    .await;
    assert_eq!(distinct.iter().filter(|result| result.is_ok()).count(), 1);
    assert!(distinct
        .iter()
        .all(|result| matches!(result, Ok((_, true)) | Err(GuildLaunchError::GrantActive))));
    assert_eq!(launch.stored(&other.share_id).await.len(), 1);

    // Many revocations end it once.
    let grant = launch.stored(&other.share_id).await.remove(0);
    let revoked = join_all((0..8).map(|_| {
        launch
            .service
            .revoke(&owner, &other.share_id, &grant.grant_id)
    }))
    .await;
    let revoked: BTreeSet<_> = revoked
        .into_iter()
        .map(|view| format!("{:?}", view.unwrap().grant))
        .collect();
    assert_eq!(revoked.len(), 1);
}

#[tokio::test]
async fn a_grant_speaks_only_for_the_share_it_was_bound_to() {
    let launch = Launch::new();
    let share = launch.world.shared("agt_a").await;
    let grant = launch.granted(&share, "key-1").await;
    assert!(grant.covers(&share));

    let differs = |change: fn(&mut GuildShare)| {
        let mut other = share.clone();
        change(&mut other);
        assert!(!grant.covers(&other));
    };
    differs(|share| share.owner = SubjectId::new(OTHER));
    differs(|share| share.guild_workspace_id = "gws_beta".into());
    differs(|share| share.share_id = GuildShareId::generate());
    differs(|share| share.current_agent_id = agent("agt_b"));
    differs(|share| share.mapping_version = 2);
    differs(|share| share.state = GuildShareState::Cancelled);
    differs(|share| share.state = GuildShareState::Closed);
    assert!(!grant.ended(Revoked, LATER.into()).covers(&share));

    // A record is read back only when it is whole.
    let broken = |change: fn(&mut GuildLaunchGrant)| {
        let mut other = grant.clone();
        change(&mut other);
        assert!(other.validate().is_err());
    };
    broken(|grant| grant.state = Ended);
    broken(|grant| *grant = grant.ended(Revoked, "soon".into()));
    broken(|grant| {
        *grant = grant.ended(Revoked, LATER.into());
        grant.state = Active;
    });
    broken(|grant| grant.expires_at = "2027-01-22T10:00:01Z".into());
    broken(|grant| grant.expires_at = grant.granted_at.clone());
    broken(|grant| grant.usage_day = "2026-13-01".into());
    broken(|grant| grant.used_today = 1);
    broken(|grant| grant.mapping_version = 0);
    broken(|grant| grant.key_sha256 = "key".into());
    broken(|grant| grant.grant_id = GuildLaunchGrantId("gsh_0".into()));
    // An ended grant stays as it ended.
    let revoked = grant.ended(Revoked, LATER.into());
    assert_eq!(revoked.validate(), Ok(()));
    assert_eq!(revoked.ended(Expired, IN_A_WEEK.into()), revoked);
}

#[test]
fn nothing_can_start_while_launches_are_off_or_a_limit_is_unconfigured() {
    let (five, twenty) = (NonZeroU32::new(5), NonZeroU32::new(20));
    let policy = |enabled, daily_limit, total_limit| GuildLaunchPolicy {
        enabled,
        daily_limit,
        total_limit,
    };
    assert_eq!(
        policy(true, five, twenty).limits(),
        Some(GuildLaunchLimits {
            daily: five.unwrap(),
            total: twenty.unwrap()
        })
    );
    assert_eq!(policy(false, five, twenty).limits(), None);
    assert_eq!(policy(true, None, twenty).limits(), None);
    assert_eq!(policy(true, five, None).limits(), None);
    assert_eq!(GuildLaunchPolicy::default().limits(), None);
}

#[tokio::test]
async fn management_needs_origin_evidence_for_grants_and_replays_only() {
    use layer2_core::sandbox::agent_io::ApprovalOrigin;
    let launch = Launch::new();
    let world = &launch.world;
    let owner = caller(OWNER);
    let first = world.shared("agt_a").await;
    let id = &first.share_id;
    world.agents.live("agt_b", OWNER);
    let prior = launch.granted(&first, "prior").await;
    // This projection knows the Agents but cannot prove key separation.
    ApprovalOrigin::AgentKey {
        id: Some("direct".into()),
        sha256: Some("a".repeat(64)),
    }
    .scope(async {
        assert_eq!(
            world
                .service
                .create(&owner, &agent("agt_a"), WORKSPACE)
                .await,
            Err(GuildShareError::Forbidden)
        );
        assert_eq!(
            world
                .service
                .replace_agent(&owner, id, 1, &agent("agt_b"))
                .await,
            Err(GuildShareError::Forbidden)
        );
        let denied = Err(GuildLaunchError::Share(GuildShareError::Forbidden));
        assert_eq!(
            launch
                .service
                .grant(&owner, id, &request(1, IN_A_WEEK), "prior")
                .await,
            denied
        );
        launch
            .service
            .revoke(&owner, id, &prior.grant_id)
            .await
            .unwrap();
        assert_eq!(
            launch
                .service
                .grant(&owner, id, &request(1, IN_A_WEEK), "new")
                .await,
            denied
        );
        world.service.cancel(&owner, id, 1).await.unwrap();
        assert_eq!(
            world.service.restore(&owner, id, 2).await,
            Err(GuildShareError::Forbidden)
        );
        assert_eq!(
            world.service.get(&owner, id).await.unwrap().state,
            GuildShareState::Cancelled
        );
    })
    .await;
    assert_eq!(launch.grants.rows().len(), 1);
    world.service.restore(&owner, id, 2).await.unwrap();
}

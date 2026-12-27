//! Runs against a disposable replica set: the unique active-grant index, the
//! database clock and the share transaction are what keep a grant bound to
//! one decision.
use super::tests::grant;
use super::*;
use crate::store::guild_shares::MongoGuildShareStore;
use layer2_core::{
    account_deletion::{AccountDeletionError, AccountStanding},
    account_presence::KnownAccounts,
    guild_shares::{
        launch::{
            GuildLaunchEndPhase, GuildLaunchError, GuildLaunchGrantRequest,
            GuildLaunchGrantService, GuildLaunchPolicy,
        },
        AgentFacts, AgentPresence, GuildShare, GuildShareAgents, GuildShareService,
        GuildShareState, GuildShareStore,
    },
    Authorization, Caller, Capability,
};
use std::{
    collections::BTreeSet,
    num::NonZeroU32,
    sync::Arc,
    time::{Duration, SystemTime},
};

const OWNER: &str = "owner-a";
const WORKSPACE: &str = "gws_alpha";

async fn migrated() -> Database {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let database = client.database(&format!(
        "cma_guild_launch_{}",
        uuid::Uuid::new_v4().simple()
    ));
    crate::store::prepare_guild_shares_for_test(&database).await;
    crate::store::prepare_guild_launch_for_test(&database).await;
    database
}

/// A time `seconds` away from this machine's clock, which the disposable
/// database shares.
fn at(seconds: i64) -> String {
    let offset = Duration::from_secs(seconds.unsigned_abs());
    let now = SystemTime::now();
    layer2_core::rfc3339_at(if seconds < 0 {
        now - offset
    } else {
        now + offset
    })
}

fn share(lineage: &[&str]) -> GuildShare {
    let agent_lineage: Vec<_> = lineage.iter().map(|id| AgentId((*id).into())).collect();
    GuildShare {
        share_id: GuildShareId::generate(),
        owner: SubjectId::new(OWNER),
        guild_workspace_id: WORKSPACE.into(),
        current_agent_id: agent_lineage.last().unwrap().clone(),
        agent_lineage,
        state: GuildShareState::Active,
        mapping_version: 1,
        created_at: at(0),
        updated_at: at(0),
    }
}

fn changed(share: &GuildShare, state: GuildShareState) -> GuildShare {
    let mut next = share.clone();
    next.state = state;
    next.mapping_version += 1;
    next
}

fn usable(share: &GuildShareId, key: &str) -> GuildLaunchGrant {
    grant(share, key, &at(0), &at(3600))
}

struct Agents;

#[async_trait::async_trait]
impl GuildShareAgents for Agents {
    async fn facts(&self, _: &AgentId) -> Result<Option<AgentFacts>, GuildShareError> {
        Ok(Some(AgentFacts {
            owner: SubjectId::new(OWNER),
            presence: AgentPresence::Present,
            turn_open: false,
            turn_running: false,
            awaiting_approval: None,
        }))
    }
}

struct Standing;

#[async_trait::async_trait]
impl AccountStanding for Standing {
    async fn erasing(&self, _: &SubjectId) -> Result<bool, AccountDeletionError> {
        Ok(false)
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn a_share_holds_one_active_grant_under_concurrent_writers() {
    let database = migrated().await;
    let (a, b) = (
        MongoGuildLaunchGrantStore::handles(&database),
        MongoGuildLaunchGrantStore::handles(&database),
    );
    let (share, other) = (GuildShareId::generate(), GuildShareId::generate());
    let (first, second) = (usable(&share, "key-1"), usable(&share, "key-2"));
    let (left, right) = tokio::join!(a.insert(&first), b.insert(&second));
    let outcomes = [left.unwrap(), right.unwrap()];
    assert!(outcomes.contains(&GuildLaunchGrantInsert::Inserted));
    assert!(outcomes.contains(&GuildLaunchGrantInsert::ActiveExists));
    let (kept, lost) = if outcomes[0] == GuildLaunchGrantInsert::Inserted {
        (first, second)
    } else {
        (second, first)
    };
    assert_eq!(a.active(&share).await.unwrap(), Some(kept.clone()));
    assert_eq!(a.get(&kept.grant_id).await.unwrap(), Some(kept.clone()));
    assert_eq!(a.get(&lost.grant_id).await.unwrap(), None);
    assert_eq!(
        a.for_key(&share, &kept.key_sha256).await.unwrap(),
        Some(kept.clone())
    );
    assert_eq!(a.for_key(&share, &lost.key_sha256).await.unwrap(), None);

    // The request key that made the grant never makes another one.
    let mut repeated = usable(&share, "fixture");
    repeated.key_sha256 = kept.key_sha256.clone();
    assert_eq!(
        a.insert(&repeated).await,
        Ok(GuildLaunchGrantInsert::KeyUsed)
    );
    // Another share is unaffected, even under the same request key.
    let mut elsewhere = usable(&other, "fixture");
    elsewhere.key_sha256 = kept.key_sha256.clone();
    assert_eq!(
        a.insert(&elsewhere).await,
        Ok(GuildLaunchGrantInsert::Inserted)
    );

    // Ending happens once. A later reason does not rewrite the first.
    let ended = a
        .end(&kept.grant_id, GuildLaunchEndReason::Revoked)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ended.state, GuildLaunchGrantState::Ended);
    let end = ended.end.clone().unwrap();
    assert_eq!(end.reason, GuildLaunchEndReason::Revoked);
    assert_eq!(end.phase, GuildLaunchEndPhase::Stopping);
    assert!(end.at >= kept.granted_at);
    assert_eq!(
        ended,
        kept.ended(GuildLaunchEndReason::Revoked, end.at.clone())
    );
    assert_eq!(
        a.end(&kept.grant_id, GuildLaunchEndReason::ShareChanged)
            .await
            .unwrap(),
        Some(ended.clone())
    );
    assert_eq!(a.active(&share).await.unwrap(), None);
    assert_eq!(a.active(&other).await.unwrap(), Some(elsewhere));

    // The share may be granted again, but not under a spent request key.
    assert_eq!(
        a.insert(&repeated).await,
        Ok(GuildLaunchGrantInsert::KeyUsed)
    );
    assert_eq!(a.insert(&lost).await, Ok(GuildLaunchGrantInsert::Inserted));
    assert_eq!(a.active(&share).await.unwrap(), Some(lost));
    assert_eq!(
        a.end(
            &GuildLaunchGrantId::generate(),
            GuildLaunchEndReason::Revoked
        )
        .await,
        Ok(None)
    );
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn a_grant_expires_on_the_database_clock() {
    let database = migrated().await;
    let store = MongoGuildLaunchGrantStore::handles(&database);
    let now = store.now().await.unwrap();
    let read = layer2_core::seconds_from_rfc3339(&now).expect("the model's time format");
    let local = layer2_core::seconds_from_rfc3339(&at(0)).unwrap();
    assert!(read.abs_diff(local) < 300, "{now}");

    // Past its expiry by the database clock; nothing local says so.
    let overdue = grant(&GuildShareId::generate(), "key-1", &at(-7200), &at(-3600));
    let current = usable(&GuildShareId::generate(), "key-1");
    for grant in [&overdue, &current] {
        assert_eq!(
            store.insert(grant).await,
            Ok(GuildLaunchGrantInsert::Inserted)
        );
    }
    let expired = store
        .end(&overdue.grant_id, GuildLaunchEndReason::Expired)
        .await
        .unwrap()
        .unwrap();
    let end = expired.end.unwrap();
    assert_eq!(end.reason, GuildLaunchEndReason::Expired);
    assert!(end.at >= now && end.at > overdue.expires_at);
    assert_eq!(store.active(&overdue.share_id).await.unwrap(), None);

    // A grant with time left cannot be expired, whoever asks.
    assert_eq!(
        store
            .end(&current.grant_id, GuildLaunchEndReason::Expired)
            .await
            .unwrap(),
        Some(current.clone())
    );
    assert_eq!(
        store.active(&current.share_id).await.unwrap(),
        Some(current)
    );
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn a_share_change_ends_its_grant_in_the_same_transaction() {
    let database = migrated().await;
    let shares = MongoGuildShareStore::handles(&database);
    let grants = MongoGuildLaunchGrantStore::handles(&database);
    let (first, second, bare) = (share(&["agt_a"]), share(&["agt_b"]), share(&["agt_c"]));
    for share in [&first, &second, &bare] {
        shares.insert(share).await.unwrap();
    }
    let (one, two) = (
        usable(&first.share_id, "key-1"),
        usable(&second.share_id, "key-1"),
    );
    for grant in [&one, &two] {
        assert_eq!(
            grants.insert(grant).await,
            Ok(GuildLaunchGrantInsert::Inserted)
        );
    }

    let cancelled = changed(&first, GuildShareState::Cancelled);
    shares.replace(1, &cancelled).await.unwrap();
    assert_eq!(
        shares.get(&first.share_id).await.unwrap(),
        Some(cancelled.clone())
    );
    // The stored grant is already ended: no reader had to notice.
    let ended = grants.get(&one.grant_id).await.unwrap().unwrap();
    let end = ended.end.clone().unwrap();
    assert_eq!(end.reason, GuildLaunchEndReason::ShareChanged);
    assert_eq!(end.phase, GuildLaunchEndPhase::Stopping);
    assert_eq!(ended, one.ended(end.reason, end.at));
    assert_eq!(grants.active(&first.share_id).await.unwrap(), None);
    assert_eq!(
        grants.active(&second.share_id).await.unwrap(),
        Some(two.clone())
    );

    // Restoring the share writes it again and leaves the ended grant ended.
    let mut restored = changed(&cancelled, GuildShareState::Active);
    shares.replace(2, &restored).await.unwrap();
    assert_eq!(grants.get(&one.grant_id).await.unwrap(), Some(ended));

    // A change that does not apply ends nothing.
    assert_eq!(
        shares
            .replace(7, &changed(&second, GuildShareState::Cancelled))
            .await,
        Err(GuildShareError::VersionConflict)
    );
    let mut taken = changed(&second, GuildShareState::Active);
    taken.agent_lineage.push(AgentId("agt_a".into()));
    taken.current_agent_id = AgentId("agt_a".into());
    assert_eq!(
        shares.replace(1, &taken).await,
        Err(GuildShareError::AgentAlreadyShared)
    );
    assert_eq!(shares.get(&second.share_id).await.unwrap(), Some(second));
    assert_eq!(grants.get(&two.grant_id).await.unwrap(), Some(two));

    // A share without a grant changes as before.
    shares
        .replace(1, &changed(&bare, GuildShareState::Cancelled))
        .await
        .unwrap();
    restored.mapping_version = 9;
    assert_eq!(
        shares.replace(2, &restored).await,
        Err(GuildShareError::VersionConflict)
    );
    let rows = database.collection::<Document>(GRANTS);
    assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 2);
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn grants_of_a_share_are_listed_newest_first_in_pages() {
    let database = migrated().await;
    let store = MongoGuildLaunchGrantStore::handles(&database);
    let (share, other) = (GuildShareId::generate(), GuildShareId::generate());
    let mut mine = Vec::new();
    // Two grants share a second, so the identifier has to break the tie.
    let tied = at(-300);
    for (key, stamp) in [
        ("key-1", at(-400)),
        ("key-2", tied.clone()),
        ("key-3", tied),
        ("key-4", at(-100)),
    ] {
        let made = grant(&share, key, &stamp, &at(3600));
        mine.push(made.ended(GuildLaunchEndReason::Revoked, stamp));
    }
    mine.push(usable(&share, "key-5"));
    let theirs = usable(&other, "key-1");
    for grant in mine.iter().chain([&theirs]) {
        assert_eq!(
            store.insert(grant).await,
            Ok(GuildLaunchGrantInsert::Inserted)
        );
    }
    mine.sort_by(|left, right| {
        (&right.granted_at, &right.grant_id).cmp(&(&left.granted_at, &left.grant_id))
    });

    let first = store.list(&share, None, 2).await.unwrap();
    assert_eq!(first, mine[..2]);
    let middle = store.list(&share, Some(&first[1]), 2).await.unwrap();
    assert_eq!(middle, mine[2..4]);
    let last = store.list(&share, Some(&middle[1]), 2).await.unwrap();
    assert_eq!(last, mine[4..]);
    assert_eq!(store.list(&share, Some(&last[0]), 2).await.unwrap(), vec![]);
    assert_eq!(store.list(&share, None, 100).await.unwrap(), mine);
    assert_eq!(store.list(&other, None, 100).await.unwrap(), vec![theirs]);
    database.drop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn concurrent_requests_through_the_service_settle_on_one_grant() {
    let database = migrated().await;
    let grants = Arc::new(MongoGuildLaunchGrantStore::handles(&database));
    let shares = Arc::new(GuildShareService::new(
        Arc::new(MongoGuildShareStore::handles(&database)),
        Arc::new(Agents),
        Arc::new(Standing),
        true,
    ));
    let service = Arc::new(GuildLaunchGrantService::new(
        shares.clone(),
        grants.clone(),
        Arc::new(MongoGuildLaunchUseStore::handles(&database)),
        Arc::new(Standing),
        Arc::new(KnownAccounts::default()),
        GuildLaunchPolicy {
            enabled: true,
            daily_limit: NonZeroU32::new(5),
            total_limit: NonZeroU32::new(20),
        },
    ));
    let caller = Caller::new(
        SubjectId::new(OWNER),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    let agent = AgentId("agt_a".into());
    let (share, _) = shares.create(&caller, &agent, WORKSPACE).await.unwrap();
    let id = share.share_id.clone();
    let request = |expected_version| GuildLaunchGrantRequest {
        expected_version,
        access: "owner".into(),
        expires_at: at(3600),
    };

    // Eight decisions under different request keys: one grant results.
    let mut calls = Vec::new();
    for index in 0..8 {
        let (service, caller, id, request) =
            (service.clone(), caller.clone(), id.clone(), request(1));
        calls.push(tokio::spawn(async move {
            service
                .grant(&caller, &id, &request, &format!("key-{index}"))
                .await
        }));
    }
    let mut made = Vec::new();
    for call in calls {
        match call.await.unwrap() {
            Ok((view, created)) => {
                assert!(created);
                made.push(view);
            }
            Err(error) => assert_eq!(error, GuildLaunchError::GrantActive),
        }
    }
    assert_eq!(made.len(), 1);
    let first = made.pop().unwrap();
    assert_eq!(first.grant.mapping_version, 1);
    assert_eq!(first.grant.agent_id, agent);
    assert_eq!(first.usage.usage_day, first.grant.granted_at[..10]);
    assert_eq!(
        (first.usage.daily_limit, first.usage.total_limit),
        (Some(5), Some(20))
    );
    assert_eq!(grants.active(&id).await.unwrap(), Some(first.grant.clone()));

    // Cancelling the share ends the grant where every replica reads it.
    shares.cancel(&caller, &id, 1).await.unwrap();
    let stored = grants.get(&first.grant.grant_id).await.unwrap().unwrap();
    assert_eq!(
        stored.end.as_ref().map(|end| end.reason),
        Some(GuildLaunchEndReason::ShareChanged)
    );
    assert_eq!(
        service.grant(&caller, &id, &request(2), "key-late").await,
        Err(GuildShareError::StateConflict.into())
    );

    // The restored share needs a decision of its own, made once under one key.
    shares.restore(&caller, &id, 2).await.unwrap();
    let mut calls = Vec::new();
    for _ in 0..8 {
        let (service, caller, id, request) =
            (service.clone(), caller.clone(), id.clone(), request(3));
        calls.push(tokio::spawn(async move {
            service.grant(&caller, &id, &request, "key-again").await
        }));
    }
    let (mut ids, mut created) = (BTreeSet::new(), 0);
    for call in calls {
        let (view, new) = call.await.unwrap().unwrap();
        assert_eq!(view.grant.mapping_version, 3);
        ids.insert(view.grant.grant_id);
        created += usize::from(new);
    }
    assert_eq!((ids.len(), created), (1, 1));
    assert!(!ids.contains(&first.grant.grant_id));
    // Both grants may fall in one second, which leaves their order to the ids.
    let page = service.list(&caller, &id, None, 10).await.unwrap();
    let active = page
        .iter()
        .filter(|view| view.grant.state == GuildLaunchGrantState::Active)
        .count();
    assert_eq!((page.len(), active), (2, 1));
    let rows = database.collection::<Document>(GRANTS);
    assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 2);

    // Revoking ends it, and the key that made it still returns that grant.
    let grant_id = ids.pop_first().unwrap();
    let revoked = service.revoke(&caller, &id, &grant_id).await.unwrap();
    assert_eq!(
        revoked.grant.end.as_ref().map(|end| end.reason),
        Some(GuildLaunchEndReason::Revoked)
    );
    let (replayed, new) = service
        .grant(&caller, &id, &request(3), "key-again")
        .await
        .unwrap();
    assert!(!new);
    assert_eq!(replayed.grant, revoked.grant);
    assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 2);
    database.drop().await.unwrap();
}

/// 2026-12-24T16:00:00.123Z in milliseconds since the Unix epoch.
const DISABLED_MS: i64 = 1_798_128_000_123;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn a_grant_keeps_when_its_owner_was_last_disabled_and_can_be_ended_alone() {
    let database = migrated().await;
    let store = MongoGuildLaunchGrantStore::handles(&database);
    let rows = database.collection::<Document>(GRANTS);
    let row = |grant: &GuildLaunchGrant| {
        let (rows, id) = (rows.clone(), grant.grant_id.as_str().to_owned());
        async move { rows.find_one(doc! {"_id": id}).await.unwrap().unwrap() }
    };
    let (share, other) = (GuildShareId::generate(), GuildShareId::generate());
    let plain = usable(&share, "key-1");
    let kept = GuildLaunchGrant {
        owner_last_disabled_ms: Some(DISABLED_MS),
        ..usable(&other, "key-2")
    };
    for grant in [&plain, &kept] {
        let inserted = store.insert(grant).await.unwrap();
        assert_eq!(inserted, GuildLaunchGrantInsert::Inserted);
    }

    // The time is there only for the grant that has one, as a date, and
    // both are read back as they were written.
    assert!(!row(&plain).await.contains_key("owner_last_disabled_at"));
    let stored = row(&kept).await;
    let named = stored.get_datetime("owner_last_disabled_at").unwrap();
    assert_eq!(named.timestamp_millis(), DISABLED_MS);
    assert_eq!(store.active(&other).await.unwrap(), Some(kept.clone()));
    let read = store.get(&plain.grant_id).await.unwrap();
    assert_eq!(read, Some(plain.clone()));

    // Ending one grant for what the source says of its owner: not with a
    // bound it was given after, and not with a bound that is no time.
    let id = &kept.grant_id;
    assert_eq!(store.end_if_given_by(id, &at(-60)).await, Ok(false));
    let unavailable = Err(GuildShareError::Unavailable);
    assert_eq!(store.end_if_given_by(id, "2026-12-24").await, unavailable);
    assert_eq!(store.active(&other).await.unwrap(), Some(kept.clone()));

    // Given by then, it is ended once, as its owner's own revocation
    // would end it, and keeps the time it was given with.
    assert_eq!(store.end_if_given_by(id, &at(60)).await, Ok(true));
    let ended = store.get(id).await.unwrap().unwrap();
    let end = ended.end.clone().unwrap();
    assert_eq!(end.reason, GuildLaunchEndReason::Revoked);
    assert_eq!(end.phase, GuildLaunchEndPhase::Stopping);
    assert_eq!(ended.owner_last_disabled_ms, Some(DISABLED_MS));
    assert_eq!(store.end_if_given_by(id, &at(60)).await, Ok(false));
    assert_eq!(store.get(id).await.unwrap(), Some(ended));

    // No other grant is touched, and one that does not exist ends nothing.
    assert_eq!(store.active(&share).await.unwrap(), Some(plain));
    let nobody = GuildLaunchGrantId::generate();
    assert_eq!(store.end_if_given_by(&nobody, &at(60)).await, Ok(false));
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn a_grant_is_written_with_what_the_source_said_of_its_owner_or_not_at_all() {
    let database = migrated().await;
    let grants = Arc::new(MongoGuildLaunchGrantStore::handles(&database));
    let shares = Arc::new(GuildShareService::new(
        Arc::new(MongoGuildShareStore::handles(&database)),
        Arc::new(Agents),
        Arc::new(Standing),
        true,
    ));
    let accounts = Arc::new(KnownAccounts::default());
    let service = GuildLaunchGrantService::new(
        shares.clone(),
        grants.clone(),
        Arc::new(MongoGuildLaunchUseStore::handles(&database)),
        Arc::new(Standing),
        accounts.clone(),
        GuildLaunchPolicy {
            enabled: true,
            daily_limit: NonZeroU32::new(5),
            total_limit: NonZeroU32::new(20),
        },
    );
    let owner = SubjectId::new(OWNER);
    let caller = Caller::new(
        owner.clone(),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    let agent = AgentId("agt_a".into());
    let (share, _) = shares.create(&caller, &agent, WORKSPACE).await.unwrap();
    let id = share.share_id.clone();
    let request = GuildLaunchGrantRequest {
        expected_version: 1,
        access: "owner".into(),
        expires_at: at(3600),
    };
    let rows = database.collection::<Document>(GRANTS);

    // Without an answer, and for an owner who cannot sign in, nothing is
    // written.
    accounts.fall_silent(true);
    let unanswered = service.grant(&caller, &id, &request, "key-1").await;
    assert_eq!(unanswered, Err(GuildShareError::Unavailable.into()));
    accounts.fall_silent(false);
    accounts.set_present(&owner, false);
    let gone = service.grant(&caller, &id, &request, "key-1").await;
    assert_eq!(gone, Err(GuildShareError::Forbidden.into()));
    assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 0);

    // Back after being disabled: the grant is written with that time.
    accounts.set_present(&owner, true);
    accounts.set_last_disabled(&owner, Some(DISABLED_MS));
    let (view, created) = service
        .grant(&caller, &id, &request, "key-1")
        .await
        .unwrap();
    assert!(created);
    assert_eq!(view.grant.owner_last_disabled_ms, Some(DISABLED_MS));
    let stored = rows.find_one(doc! {}).await.unwrap().unwrap();
    let named = stored.get_datetime("owner_last_disabled_at").unwrap();
    assert_eq!(named.timestamp_millis(), DISABLED_MS);
    assert_eq!(grants.active(&id).await.unwrap(), Some(view.grant));
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn a_grant_this_version_cannot_read_is_told_from_a_store_out_of_reach() {
    let database = migrated().await;
    let store = MongoGuildLaunchGrantStore::handles(&database);
    let (share, other) = (GuildShareId::generate(), GuildShareId::generate());
    let earlier = grant(&share, "key-1", &at(-400), &at(3600));
    store.insert(&earlier).await.unwrap();
    let ended = store.end(&earlier.grant_id, GuildLaunchEndReason::Revoked);
    assert!(ended.await.unwrap().is_some());
    store.insert(&usable(&share, "key-2")).await.unwrap();
    store.insert(&usable(&other, "key-3")).await.unwrap();
    assert_eq!(store.unreadable(&share).await, Ok(false));

    // The share's earlier grant is one a later version wrote.
    let rows = database.collection::<Document>(GRANTS);
    let later = doc! {"$set":{"document_schema_version":2_i64}};
    let written = rows.update_one(doc! {"_id":earlier.grant_id.as_str()}, later);
    assert_eq!(written.await.unwrap().matched_count, 1);
    // The grant in force still reads. The share's grants together fail
    // as a store out of reach does, and asked, the store says which it is.
    assert!(store.active(&share).await.unwrap().is_some());
    let listed = store.list(&share, None, 16).await;
    assert_eq!(listed, Err(GuildShareError::Unavailable));
    assert_eq!(store.unreadable(&share).await, Ok(true));
    // Another share's grants are not held to be unreadable for it.
    assert_eq!(store.unreadable(&other).await, Ok(false));
    database.drop().await.unwrap();
}

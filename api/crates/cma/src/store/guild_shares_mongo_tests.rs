//! Runs against a disposable replica set: the unique lineage index and the
//! conditional replace are what make concurrent requests settle on one share.
use super::tests::share;
use super::*;
use crate::store::migrations::guild_shares as schema;
use cma_trigger::guild_shares::{AgentFacts, AgentPresence, GuildShareAgents, GuildShareService};

use layer2_core::{
    account_deletion::{AccountDeletionError, AccountStanding},
    Authorization, Caller, Capability,
};
use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex},
};

const OWNER: &str = "owner-a";
const OTHER: &str = "owner-b";
const WORKSPACE: &str = "gws_alpha";

async fn database() -> Database {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    client.database(&format!(
        "cma_guild_shares_{}",
        uuid::Uuid::new_v4().simple()
    ))
}

async fn migrated() -> Database {
    let database = database().await;
    for (_, index) in schema::inspect(&database).await.unwrap() {
        assert!(schema::create(&database, index).await.unwrap());
    }
    database
}

fn agent(id: &str) -> AgentId {
    AgentId(id.into())
}

fn continued(share: &GuildShare, successor: &str) -> GuildShare {
    let mut next = share.clone();
    next.agent_lineage.push(agent(successor));
    next.current_agent_id = agent(successor);
    next.mapping_version += 1;
    next
}

#[derive(Default)]
struct Agents(Mutex<BTreeSet<String>>);

impl Agents {
    fn live(ids: &[&str]) -> Arc<Self> {
        Arc::new(Self(Mutex::new(
            ids.iter().map(|id| (*id).to_owned()).collect(),
        )))
    }
    fn erase(&self, id: &AgentId) {
        self.0.lock().unwrap().remove(id.as_str());
    }
}

#[async_trait::async_trait]
impl GuildShareAgents for Agents {
    async fn facts(&self, id: &AgentId) -> Result<Option<AgentFacts>, GuildShareError> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .contains(id.as_str())
            .then(|| AgentFacts {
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
async fn serving_waits_for_the_whole_schema_step_and_refuses_drift() {
    let database = database().await;
    const UNMIGRATED: Result<(), &str> = Err("guild share schema must be migrated");
    assert_eq!(ready(&database).await, UNMIGRATED);
    let mut pending = schema::inspect(&database).await.unwrap();
    assert_eq!(pending.len(), 2);
    assert!(database.list_collection_names().await.unwrap().is_empty());

    let (collection, last) = pending.pop().unwrap();
    assert_eq!(collection, COLLECTION);
    for (_, index) in pending {
        assert!(schema::create(&database, index).await.unwrap());
    }
    assert_eq!(ready(&database).await, UNMIGRATED);
    assert!(schema::create(&database, last.clone()).await.unwrap());
    assert!(!schema::create(&database, last).await.unwrap());
    assert!(schema::inspect(&database).await.unwrap().is_empty());
    assert!(
        schema::create(&database, doc! {"name":"other","key":{"owner":1}})
            .await
            .is_err()
    );
    // A change to a share also writes its launch grant, so that schema is
    // required as well.
    assert_eq!(
        ready(&database).await,
        Err("guild launch schema must be migrated")
    );
    crate::store::prepare_guild_launch_for_test(&database).await;
    // Work begun under a grant is stopped by what is recorded against its
    // use, so that schema is required too.
    assert_eq!(
        ready(&database).await,
        Err("guild launch mark schema must be migrated")
    );
    crate::store::prepare_guild_launch_marks_for_test(&database).await;
    // The disposable replica set authenticates no user, so the schema checks
    // pass and the privilege check is the one that still refuses.
    assert_eq!(
        ready(&database).await,
        Err("guild share authority is incomplete")
    );

    database
        .run_command(doc! {"createIndexes":COLLECTION,
        "indexes":[{"name":"unexpected","key":{"state":1}}]})
        .await
        .unwrap();
    assert_eq!(ready(&database).await, Err("guild share index drift"));
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn an_agent_holds_one_share_per_workspace_under_concurrent_writers() {
    let database = migrated().await;
    let (a, b) = (
        MongoGuildShareStore::handles(&database),
        MongoGuildShareStore::handles(&database),
    );
    let owner = SubjectId::new(OWNER);
    let (first, second) = (
        share(OWNER, WORKSPACE, &["agt_a"]),
        share(OWNER, WORKSPACE, &["agt_a"]),
    );
    let (left, right) = tokio::join!(a.insert(&first), b.insert(&second));
    assert_ne!(left.is_ok(), right.is_ok());
    assert!([left, right].contains(&Err(GuildShareError::AgentAlreadyShared)));
    let kept = a
        .for_agent(&owner, WORKSPACE, &agent("agt_a"))
        .await
        .unwrap()
        .unwrap();
    assert!(kept == first || kept == second);
    assert_eq!(a.get(&kept.share_id).await.unwrap(), Some(kept.clone()));

    // Another workspace and another owner are separate shares.
    a.insert(&share(OWNER, "gws_beta", &["agt_a"]))
        .await
        .unwrap();
    a.insert(&share(OTHER, WORKSPACE, &["agt_a"]))
        .await
        .unwrap();

    // An Agent that served one share cannot be taken over by another.
    let other = share(OWNER, WORKSPACE, &["agt_b"]);
    a.insert(&other).await.unwrap();
    assert_eq!(
        a.replace(1, &continued(&other, "agt_a")).await,
        Err(GuildShareError::AgentAlreadyShared)
    );
    assert_eq!(a.get(&other.share_id).await.unwrap(), Some(other));
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn a_change_applies_only_to_the_version_it_read() {
    let database = migrated().await;
    let (a, b) = (
        MongoGuildShareStore::handles(&database),
        MongoGuildShareStore::handles(&database),
    );
    let owner = SubjectId::new(OWNER);
    let first = share(OWNER, WORKSPACE, &["agt_a"]);
    a.insert(&first).await.unwrap();

    let (left, right) = (continued(&first, "agt_b"), continued(&first, "agt_c"));
    let (l, r) = tokio::join!(a.replace(1, &left), b.replace(1, &right));
    assert_ne!(l.is_ok(), r.is_ok());
    assert!([l.clone(), r].contains(&Err(GuildShareError::VersionConflict)));
    let (winner, loser) = if l.is_ok() {
        (left, right)
    } else {
        (right, left)
    };
    assert_eq!(a.get(&first.share_id).await.unwrap(), Some(winner.clone()));
    // The replaced Agent still leads to its share; the losing one is free.
    for held in &winner.agent_lineage {
        assert_eq!(
            a.for_agent(&owner, WORKSPACE, held).await.unwrap(),
            Some(winner.clone())
        );
    }
    assert_eq!(
        a.for_agent(&owner, WORKSPACE, &loser.current_agent_id)
            .await
            .unwrap(),
        None
    );

    // A late request built on the first version changes nothing.
    let mut late = first.clone();
    late.state = GuildShareState::Cancelled;
    late.mapping_version = 2;
    assert_eq!(
        a.replace(1, &late).await,
        Err(GuildShareError::VersionConflict)
    );
    // Nor does a write that names another owner.
    let mut foreign = winner.clone();
    foreign.owner = SubjectId::new(OTHER);
    foreign.mapping_version = 3;
    assert_eq!(
        a.replace(2, &foreign).await,
        Err(GuildShareError::VersionConflict)
    );
    assert_eq!(a.get(&first.share_id).await.unwrap(), Some(winner));
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn an_owner_lists_only_their_own_shares_in_pages() {
    let database = migrated().await;
    let store = MongoGuildShareStore::handles(&database);
    let owner = SubjectId::new(OWNER);
    let mut mine = Vec::new();
    for workspace in ["gws_alpha", "gws_beta", "gws_gamma"] {
        let share = share(OWNER, workspace, &["agt_a"]);
        store.insert(&share).await.unwrap();
        mine.push(share);
    }
    let theirs = share(OTHER, WORKSPACE, &["agt_z"]);
    store.insert(&theirs).await.unwrap();
    mine.sort_by(|left, right| left.share_id.cmp(&right.share_id));

    let page = store.list(&owner, None, 2).await.unwrap();
    assert_eq!(page, mine[..2]);
    let rest = store
        .list(&owner, Some(&page[1].share_id), 2)
        .await
        .unwrap();
    assert_eq!(rest, mine[2..]);
    assert_eq!(
        store.list(&SubjectId::new(OTHER), None, 10).await.unwrap(),
        vec![theirs]
    );
    database.drop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn concurrent_requests_through_the_service_settle_on_one_share() {
    let database = migrated().await;
    let store = Arc::new(MongoGuildShareStore::handles(&database));
    let agents = Agents::live(&["agt_a", "agt_b", "agt_c", "agt_d"]);
    let service = Arc::new(GuildShareService::new(
        store.clone(),
        agents.clone(),
        Arc::new(Standing),
        true,
    ));
    let caller = Caller::new(
        SubjectId::new(OWNER),
        Authorization::new([Capability::UseOwnSandboxes]),
    );

    let mut requests = Vec::new();
    for _ in 0..8 {
        let (service, caller) = (service.clone(), caller.clone());
        requests.push(tokio::spawn(async move {
            service.create(&caller, &agent("agt_a"), WORKSPACE).await
        }));
    }
    let mut ids = BTreeSet::new();
    let mut created = 0;
    for request in requests {
        let (share, new) = request.await.unwrap().unwrap();
        ids.insert(share.share_id);
        created += usize::from(new);
    }
    assert_eq!((ids.len(), created), (1, 1));
    let rows = database.collection::<Document>(COLLECTION);
    assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 1);
    let id = ids.pop_first().unwrap();

    // Two replacements built on the same version: one current Agent results.
    let (b, c) = (agent("agt_b"), agent("agt_c"));
    let (left, right) = tokio::join!(
        service.replace_agent(&caller, &id, 1, &b),
        service.replace_agent(&caller, &id, 1, &c)
    );
    assert_ne!(left.is_ok(), right.is_ok());
    let current = service.resolve(&id).await.unwrap().unwrap().share;
    assert_eq!(current.mapping_version, 2);
    assert_eq!(current.agent_lineage.len(), 2);
    assert_eq!(left.or(right).unwrap(), current);

    // Deleting the current Agent closes the share where every replica reads it.
    agents.erase(&current.current_agent_id);
    let closed = service.resolve(&id).await.unwrap().unwrap().share;
    assert_eq!(closed.state, GuildShareState::Closed);
    assert_eq!(store.get(&id).await.unwrap(), Some(closed.clone()));
    assert_eq!(closed.mapping_version, 3);

    // A new Agent shared with the same workspace starts a share of its own.
    let (fresh, new) = service
        .create(&caller, &agent("agt_d"), WORKSPACE)
        .await
        .unwrap();
    assert!(new);
    assert_ne!(fresh.share_id, id);
    assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 2);
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn a_record_this_version_cannot_read_is_told_from_a_store_out_of_reach() {
    let database = migrated().await;
    let store = MongoGuildShareStore::handles(&database);
    let plain = share(OWNER, WORKSPACE, &["agt_a"]);
    let later = share(OWNER, WORKSPACE, &["agt_b"]);
    let torn = share(OWNER, WORKSPACE, &["agt_c"]);
    for share in [&plain, &later, &torn] {
        store.insert(share).await.unwrap();
    }
    // One written by a version that knows more, one as no version writes.
    let rows = database.collection::<Document>(COLLECTION);
    let known_later = doc! {"$set":{"shown_as":"a later version"}};
    let unbounded = doc! {"$set":{"mapping_version":-1_i64}};
    for (share, change) in [(&later, known_later), (&torn, unbounded)] {
        let written = rows.update_one(doc! {"_id":share.share_id.as_str()}, change);
        assert_eq!(written.await.unwrap().matched_count, 1);
        // Read, it fails as a store out of reach does. Asked, the store
        // says which of the two it is.
        let read = store.get(&share.share_id).await;
        assert_eq!(read, Err(GuildShareError::Unavailable));
        assert_eq!(store.unreadable(&share.share_id).await, Ok(true));
    }
    assert_eq!(store.unreadable(&plain.share_id).await, Ok(false));
    // A share with no record is not one that cannot be read.
    let absent = GuildShareId::generate();
    assert_eq!(store.unreadable(&absent).await, Ok(false));
    database.drop().await.unwrap();
}

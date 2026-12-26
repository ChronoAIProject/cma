//! What an Agent's owner does, with the Guild program in Guild's place:
//! taking the grant back, leaving the workspace, having the account
//! deleted, and leaving an approval unanswered.
use super::*;
use crate::store::guild_launch::{GRANTS, USES};
use mongodb::bson::Bson;

/// What the people of a workspace read of work that came back for these.
const GRANT_ENDED: &str = "The owner's permission for this Agent to take work has ended.";
const APPROVAL_OVERDUE: &str = "The Agent asked its owner to approve a step and got no answer \
    in time. The work can go on once it is resumed.";

impl Stage {
    /// Rounds until the grant has ended for `reason` with nothing left to
    /// do about its end.
    async fn grant_ends(&self, reason: &str) {
        let since = Instant::now();
        while self.world.ended().await != done(reason) {
            Self::patient(since, "the grant has not ended so");
            tokio::time::sleep(STEP).await;
            self.pass().await;
        }
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI and the Guild program named by CMA_TEST_GUILD_MOCK"]
async fn a_grant_taken_back_stops_the_work_gives_it_back_and_takes_the_agent_off_the_list() {
    let stage = Stage::open("guild_mock_revoke").await;
    let item = stage.gives(TITLE, json!({})).await;
    let (_, command) = stage.begins().await;

    // The owner takes the grant back while the Agent works. The turn is
    // stopped, and Guild has the work back with what the turn used. It
    // is not held against the work as a try.
    stage.world.revoke().await;
    stage.stops(&command, 1).await;
    stage.grant_ends("revoked").await;
    stage.lets_go().await;
    let runs = stage.runs(&item).await;
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0]["state"], "released");
    assert_eq!(runs[0]["note"], GRANT_ENDED);
    assert_eq!(runs[0]["usage"]["input_tokens"], USED.0);
    assert_eq!(stage.counts(&item).await, (0, 1));

    // The workspace no longer lists the Agent. Guild asks who gave the
    // work what is to become of it, and gives it to nobody meanwhile.
    stage.agent_is("archived").await;
    stage.idles().await;
    assert!(stage.world.held().await.is_none());
    assert_eq!(stage.run_states(&item).await, ["released"]);
    let left = stage.item(&item).await;
    assert_eq!(left["status"], "waiting");
    assert_eq!(left["waiting_for"]["type"], "decision");
    assert_eq!(stage.world.uses().await.len(), 1);
    stage.sending_is("healthy").await;
    stage.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI and the Guild program named by CMA_TEST_GUILD_MOCK"]
async fn an_owner_who_left_the_workspace_is_listed_again_only_by_a_new_grant() {
    let mut stage = Stage::open("guild_mock_leave").await;
    let agent = stage.agent_is("active").await;

    // The owner leaves the workspace. Where Guild lets nobody leave by
    // themselves, its keeper takes them out.
    let member = stage.place(&format!("/members/{}", stage.owner));
    let leaves = stage
        .guild
        .asks(&stage.owner, Method::DELETE, &member, Value::Null);
    if leaves.await.0 != 204 {
        let taken_out = stage
            .guild
            .asks(KEEPER, Method::DELETE, &member, Value::Null);
        assert_eq!(taken_out.await.0, 204);
    }
    // Guild takes the Agent off its list by itself. The grant ends for
    // that, as nothing the owner did here.
    stage.grant_ends("removed_from_workspace").await;
    assert_eq!(stage.agent_is("archived").await, agent);

    // The owner comes back. The Agent is not listed again for that: the
    // grant they gave has ended.
    let joins = json!({"display_name": "Owner", "role": "member"});
    stage.guild.does(KEEPER, Method::PUT, &member, joins).await;
    stage.idles().await;
    assert_eq!(stage.agent_is("archived").await, agent);
    assert_eq!(stage.world.ended().await, done("removed_from_workspace"));

    // They give a new grant. The Agent is listed under it, and works.
    let request = GuildLaunchGrantRequest {
        expected_version: stage.world.share.mapping_version,
        access: "owner".into(),
        expires_at: at(3600),
    };
    let share = &stage.world.share.share_id;
    let renewed = stage
        .world
        .grants
        .grant(&stage.world.owner, share, &request, "grant-key-2");
    let (renewed, created) = renewed.await.unwrap();
    assert!(created);
    stage.world.grant = renewed.grant;
    assert_eq!(stage.agent_is("active").await, agent);
    let item = stage.gives(TITLE, json!({})).await;
    let (_, command) = stage.begins().await;
    stage.world.answers(&command, ANSWER).await;
    let done = stage.item_is(&item, "completed").await;
    assert_eq!(done["result"]["summary"], ANSWER);
    stage.lets_go().await;
    stage.sending_is("healthy").await;
    stage.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI and the Guild program named by CMA_TEST_GUILD_MOCK"]
async fn an_owner_whose_account_is_deleted_leaves_no_agent_listed_and_no_work_held() {
    let stage = Stage::open("guild_mock_erase").await;
    let agent = stage.agent_is("active").await;
    let item = stage.gives(TITLE, json!({})).await;
    stage.begins().await;

    // The owner has their account deleted while the Agent works. The
    // deletion erases their records once their sandbox is retired, which
    // is its provider's work and is not run here. What it does with the
    // share is run as it is, and the grant and what was begun under it
    // are deleted as it deletes them: by their owner. What the workspace
    // was told of the share and the work held from it stay, for as long
    // as it takes to tell Guild.
    let owner = &stage.world.agent.owner;
    let database = &stage.world.database;
    let deletions = MongoAccountDeletionStore::open(database).await.unwrap();
    let now = at(0);
    let requested = deletions.request(owner, "erase-owner", &now);
    requested.await.unwrap();
    let theirs = doc! {"owner": owner.as_str()};
    let shares = [Bson::String(stage.world.share.share_id.to_string())];
    let erased =
        crate::store::account_erasure::test_erase_guild_shares(database, &shares, theirs.clone());
    assert!(matches!(erased.await, Ok(1)));
    for collection in [GRANTS, USES, MARKS] {
        let rows = database.collection::<Document>(collection);
        rows.delete_many(theirs.clone()).await.unwrap();
    }

    // The workspace no longer lists the Agent, and counts no work as
    // held by it. Nothing of the share is left on record here.
    assert_eq!(stage.agent_is("archived").await, agent);
    stage.lets_go().await;
    stage.idles().await;
    assert_eq!(stage.run_states(&item).await, ["revoked"]);
    let left = stage.item(&item).await;
    assert_eq!(left["status"], "waiting");
    assert_eq!(left["waiting_for"]["type"], "decision");
    assert_eq!(left["attempts"], 0);
    let told = stage.world.database.collection::<Document>(REGISTRATIONS);
    assert_eq!(told.count_documents(doc! {}).await.unwrap(), 0);
    stage.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI and the Guild program named by CMA_TEST_GUILD_MOCK"]
async fn work_left_waiting_for_its_owners_approval_waits_at_guild_and_goes_on_once_resumed() {
    let stage = Stage::open_within("guild_mock_wait", Some(WAIT)).await;
    let item = stage.gives(TITLE, json!({})).await;
    let (record, command) = stage.begins().await;

    // The turn asks its owner to approve a step. Half an hour passes
    // with no answer, and the turn is stopped. Guild is told that the
    // work waits for the owner, with what the turn used.
    stage.world.asks("approval-1").await;
    stage.pass().await;
    stage.world.ago(&record, "waiting_since", 1801).await;
    stage.stops(&command, 1).await;
    let waits = stage.item_is(&item, "waiting").await;
    assert_eq!(waits["waiting_for"]["type"], "authorization");
    assert_eq!(waits["waiting_for"]["reason"], APPROVAL_OVERDUE);
    assert_eq!(waits["usage"]["input_tokens"], USED.0);
    assert_eq!(waits["attempts"], 0);
    assert_eq!(stage.run_states(&item).await, ["paused"]);
    stage.lets_go().await;
    stage.idles().await;
    assert_eq!(stage.world.uses().await.len(), 1);

    // The owner has the work go on at Guild. It is given out again and
    // done.
    let resume = stage.place(&format!("/work-items/{item}/resume"));
    stage
        .guild
        .does(&stage.owner, Method::POST, &resume, json!({}))
        .await;
    let (_, again) = stage.begins().await;
    stage.world.answers(&again, ANSWER).await;
    let done = stage.item_is(&item, "completed").await;
    assert_eq!(done["result"]["summary"], ANSWER);
    assert_eq!(stage.run_states(&item).await, ["paused", "submitted"]);
    stage.lets_go().await;
    stage.sending_is("healthy").await;
    stage.close().await;
}

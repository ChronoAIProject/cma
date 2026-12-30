//! What a workspace and Guild itself do, with the Guild program in
//! Guild's place: the workspace ends its connection to this service and
//! makes it again, the workspace is stopped and started, and Guild stops
//! answering, or is gone, while work is held from it.
use super::*;
use layer2_core::guild_shares::work::HOLD_SECONDS;

impl Stage {
    /// The record of the work held is as it would be twenty-five seconds
    /// before the time Guild gave for it is over, as time alone would
    /// have made it.
    async fn is_nearly_over(&self) {
        let almost = i64::try_from(HOLD_SECONDS).unwrap() - 25;
        let now = mongodb::bson::DateTime::now().timestamp_millis();
        let since = mongodb::bson::DateTime::from_millis(now - 1000 * almost);
        let id = self.world.share.share_id.as_str();
        let held = doc! {"$set": {"held_from": since}};
        self.world.write(RUNS, id, held).await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI and the Guild program named by CMA_TEST_GUILD_MOCK"]
async fn a_workspace_that_connects_again_has_its_agent_back_without_asking_the_owner() {
    let stage = Stage::open("guild_mock_reconnect").await;
    let agent = stage.agent_is("active").await;

    // The workspace ends its connection to this service. Guild takes
    // the Agent off its list by itself. The owner's grant stands: they
    // took nothing back.
    let connection = stage.place(&format!("/runtimes/{}", stage.runtime));
    let ended = stage
        .guild
        .asks(KEEPER, Method::DELETE, &connection, Value::Null);
    assert_eq!(ended.await.0, 204);
    assert_eq!(stage.agent_is("archived").await, agent);
    stage.idles().await;
    assert_eq!(stage.world.ended().await, None);
    assert_eq!(stage.agent_is("archived").await, agent);

    // It makes the connection again. The Agent is listed as before under
    // the grant that stands, and works.
    let scopes = json!({"scopes": ["agents_manage", "work_perform"]});
    stage
        .guild
        .does(KEEPER, Method::PUT, &connection, scopes)
        .await;
    assert_eq!(stage.agent_is("active").await, agent);
    assert_eq!(stage.world.ended().await, None);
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
async fn work_of_a_stopped_workspace_is_stopped_first_and_given_back_with_what_it_used() {
    let stage = Stage::open("guild_mock_halt").await;
    let item = stage.gives(TITLE, json!({})).await;
    let (_, command) = stage.begins().await;

    // The workspace is stopped at Guild, which says so. The turn is
    // stopped first. Only then is the work given back, with what the
    // turn used, and not held against the work as a try.
    let stop = format!("/v1/admin/workspaces/{}/stop", stage.workspace);
    let reason = json!({"reason": "review"});
    stage.guild.does(KEEPER, Method::PUT, &stop, reason).await;
    stage.stop_is_asked(1).await;
    stage.idles().await;
    assert_eq!(stage.run_states(&item).await, ["active"]);
    assert!(stage.world.held().await.is_some());
    assert!(stage.stopped(&command, 1).await);
    stage.lets_go().await;
    let runs = stage.runs(&item).await;
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0]["state"], "released");
    let stopped = "The workspace was stopped, and the Agent's work for it with it.";
    assert_eq!(runs[0]["note"], stopped);
    assert_eq!(runs[0]["usage"]["input_tokens"], USED.0);
    assert_eq!(runs[0]["usage"]["output_tokens"], USED.1);
    let back = stage.item(&item).await;
    assert_eq!(back["status"], "queued");
    assert_eq!(back["holds"], json!(["stopped"]));
    assert_eq!(stage.counts(&item).await, (0, 0));

    // While it is stopped nothing is taken from it.
    stage.idles().await;
    assert!(stage.world.held().await.is_none());
    assert_eq!(stage.world.uses().await.len(), 1);

    // It is started again. Guild gives the work out again, and it is
    // done.
    stage
        .guild
        .asks(KEEPER, Method::DELETE, &stop, Value::Null)
        .await;
    let (_, again) = stage.begins().await;
    stage.world.answers(&again, ANSWER).await;
    let done = stage.item_is(&item, "completed").await;
    assert_eq!(done["result"]["summary"], ANSWER);
    assert_eq!(stage.run_states(&item).await, ["released", "submitted"]);
    stage.lets_go().await;
    stage.sending_is("healthy").await;
    stage.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI and the Guild program named by CMA_TEST_GUILD_MOCK"]
async fn an_agent_a_stopped_workspace_would_not_list_is_listed_once_it_is_started() {
    let stage = Stage::open("guild_mock_halted_list").await;

    // The workspace is stopped at Guild before it heard of the Agent.
    // Guild will not list it and says why, the way its version says
    // that. It is read as the stop it is, and the grant stands.
    let stop = format!("/v1/admin/workspaces/{}/stop", stage.workspace);
    let reason = json!({"reason": "review"});
    stage.guild.does(KEEPER, Method::PUT, &stop, reason).await;
    stage.idles().await;
    let told = stage.world.database.collection::<Document>(REGISTRATIONS);
    let id = stage.world.share.share_id.as_str();
    let refused = told.find_one(doc! {"_id": id}).await.unwrap().unwrap();
    assert_eq!(refused.get_str("refusal").ok(), Some("workspace_stopped"));
    let listed = stage.guild.reads(KEEPER, &stage.place("/agents")).await;
    let ours = |agent: &Value| agent["runtime_id"] == stage.runtime.as_str();
    assert!(!listed["items"].as_array().unwrap().iter().any(ours));
    assert_eq!(stage.world.ended().await, None);

    // It is started again. The Agent is listed under the grant that
    // stands, and works.
    stage
        .guild
        .asks(KEEPER, Method::DELETE, &stop, Value::Null)
        .await;
    stage.agent_is("active").await;
    let listed = told.find_one(doc! {"_id": id}).await.unwrap().unwrap();
    assert_eq!(listed.get_str("refusal").ok(), None);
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
async fn work_guild_cannot_be_told_is_held_is_stopped_before_guild_stops_waiting_for_it() {
    let stage = Stage::open("guild_mock_silent").await;
    let item = stage.gives(TITLE, json!({})).await;
    let (_, command) = stage.begins().await;

    // Guild stops answering. It keeps what it knows, and hears nothing.
    // The time to tell it that the work is held comes, and it is tried.
    stage.guild.held_still(true);
    stage.overdue(RUNS, "keep_due").await;
    stage.carries().await;
    assert!(stage.world.stops().await.is_empty());
    let unanswered = stage.world.held().await.unwrap();
    assert_eq!(unanswered.get_i64("attempts").ok(), Some(1));

    // Half a minute before Guild stops waiting it has still not been
    // told. The turn is stopped: nothing is done for work that Guild
    // may by then have given to someone else.
    stage.is_nearly_over().await;
    stage.carries().await;
    assert!(stage.stopped(&command, 1).await);

    // Guild answers again before its own wait is over. It is told once
    // what became of the work, and has it back.
    stage.guild.held_still(false);
    stage.lets_go().await;
    let runs = stage.runs(&item).await;
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0]["state"], "released");
    let unreachable =
        "The Agent's service did not reach the workspace in time and stopped the work.";
    assert_eq!(runs[0]["note"], unreachable);
    assert_eq!(stage.counts(&item).await, (0, 1));

    // Guild gives the work out again, and it is done.
    let (_, again) = stage.begins().await;
    stage.world.answers(&again, ANSWER).await;
    let done = stage.item_is(&item, "completed").await;
    assert_eq!(done["result"]["summary"], ANSWER);
    assert_eq!(stage.run_states(&item).await, ["released", "submitted"]);
    stage.lets_go().await;
    stage.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI and the Guild program named by CMA_TEST_GUILD_MOCK"]
async fn work_held_from_a_guild_that_is_gone_is_stopped_in_time_and_its_ending_kept() {
    let stage = Stage::open("guild_mock_gone").await;
    stage.gives(TITLE, json!({})).await;
    let (_, command) = stage.begins().await;

    // The Guild program is ended. Nobody listens where it did, and what
    // it knew is gone. The time to tell it that the work is held comes,
    // and it is tried.
    stage.guild.ended();
    stage.overdue(RUNS, "keep_due").await;
    stage.carries().await;
    assert!(stage.world.stops().await.is_empty());
    let unanswered = stage.world.held().await.unwrap();
    assert_eq!(unanswered.get_i64("attempts").ok(), Some(1));

    // Half a minute before the time it gave is over, the turn is stopped.
    stage.is_nearly_over().await;
    stage.carries().await;
    assert!(stage.stopped(&command, 1).await);

    // What became of the work is on record, to be told to a Guild that
    // answers. Nothing else is begun or stopped meanwhile.
    stage.idles().await;
    let kept = stage.world.held().await.unwrap();
    assert_eq!(kept.get_str("phase").ok(), Some("finishing"));
    assert_eq!(stage.world.stops().await.len(), 1);
    assert_eq!(stage.world.uses().await.len(), 1);
    stage.close().await;
}

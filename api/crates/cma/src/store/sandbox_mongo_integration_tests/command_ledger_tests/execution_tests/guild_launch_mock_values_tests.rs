//! Work that asks for values, with the Guild program in Guild's place.
//!
//! This version takes no values from a turn. What a version that does
//! writes to the record of held work is written here by hand, and the
//! work is handed in with it. Guild is then asked what it has.
use super::*;
use cma_trigger::guild_shares::work::GuildValues;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI and the Guild program named by CMA_TEST_GUILD_MOCK"]
async fn work_whose_record_holds_values_is_handed_in_with_them() {
    let stage = Stage::open("guild_mock_values").await;
    let agent = stage.agent_is("active").await;
    // The owner gives the Agent work that asks for a value it can be
    // done without. Guild gives work that requires one only to an Agent
    // listed as handing values in, and this one is not.
    let wanted = json!([{"name": "passes", "type": "boolean", "required": false,
        "description": "Whether the build passes."}]);
    let work = json!({"title": TITLE, "goal": "Say whether the build passes.",
        "assignee": {"type": "agent", "id": agent}, "expected_values": wanted});
    let path = stage.place("/work-items");
    let owner = stage.owner.as_str();
    let (status, said) = stage.guild.asks(owner, Method::POST, &path, work).await;
    if status == 400 {
        // A Guild from before work asked for values takes no such list,
        // so it gives no work that has one.
        assert_eq!(said["code"], "invalid_request", "{said}");
        assert_eq!(said["errors"][0]["field"], "/expected_values", "{said}");
        eprintln!("this Guild does not know of values work asks for: nothing to hand in");
        stage.close().await;
        return;
    }
    assert_eq!(status, 201, "{said}");
    let item = word(&said, "/id");
    let (_, command) = stage.begins().await;

    // What the turn gave, as it is written: beside a fresh claim, on the
    // record of the work held.
    let values = GuildValues {
        required: false,
        taken: Some(r#"{"passes":true}"#.into()),
        unfit: 0,
        withheld: false,
    };
    let stored = mongodb::bson::serialize_to_document(&values).unwrap();
    let id = stage.world.share.share_id.as_str();
    let written = doc! {"$set": {"values": stored}, "$inc": {"claim": 1_i64}};
    stage.world.write(RUNS, id, written).await;

    // The turn ends. Guild has the work as done, with the answer and
    // with the values where a program reads them.
    let ended = stage.world.answers(&command, ANSWER).await;
    assert_eq!(ended, AgentResponseStatus::Completed);
    let done = stage.item_is(&item, "completed").await;
    assert_eq!(done["result"]["summary"], ANSWER);
    let read = json!({"values": {"passes": true}});
    assert_eq!(done["result"]["output"], read);
    assert_eq!(stage.run_states(&item).await, ["submitted"]);
    stage.lets_go().await;
    stage.close().await;
}

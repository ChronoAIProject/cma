//! Work that asks for values, with the Guild program in Guild's place:
//! the Agent is listed as handing them in, is shown what the work asks
//! for, gives values in its turn, and Guild is asked what it has.
//!
//! As everywhere in these tests the turn is not run. What the Agent
//! would do with its tool is done here by calling what the tool calls,
//! as the turn, with the turn reference that was sent to the Agent.
use super::*;
use cma_trigger::guild_shares::work::{
    GuildQuestionCaller, GuildValueFault as Fault, GuildValues, GuildValuesError, GuildValuesTaken,
    GuildValuesTool,
};

const PASSES: &str = "Whether the build passes.";

fn wants(name: &str, kind: &str, required: bool, meant: &str) -> Value {
    json!({"name": name, "type": kind, "required": required, "description": meant})
}

impl Stage {
    /// As a deployment that is set to list Agents as handing values in.
    fn hands_values_in(&mut self) {
        let store = &self.world.process.store;
        let screen = Arc::new(self.scanner.screen());
        let client = self.client.clone();
        let rounds =
            crate::composition::guild_registration_rounds(store, client, screen, self.world.policy);
        self.listing = rounds.handing_in_values(true);
    }

    /// What Guild says the Agent can do besides returning text.
    async fn supports(&self) -> Value {
        let listed = self.guild.reads(KEEPER, &self.place("/agents")).await;
        let agents = listed["items"].as_array().cloned().unwrap_or_default();
        let ours = |agent: &&Value| agent["runtime_id"] == self.runtime.as_str();
        let agent = agents.iter().find(ours).expect("Guild lists the Agent");
        agent.get("supports").cloned().unwrap_or(Value::Null)
    }

    /// The owner gives `agent` work that asks for `wanted`. `None` from
    /// a Guild from before work asked for values: it takes no such list,
    /// so it gives no work that has one.
    async fn gives_wanting(&self, agent: &str, wanted: Value) -> Option<String> {
        let work = json!({"title": TITLE, "goal": "Say whether the build passes.",
            "assignee": {"type": "agent", "id": agent}, "expected_values": wanted});
        let path = self.place("/work-items");
        let owner = self.owner.as_str();
        let (status, said) = self.guild.asks(owner, Method::POST, &path, work).await;
        if status == 400 {
            assert_eq!(said["code"], "invalid_request", "{said}");
            assert_eq!(said["errors"][0]["field"], "/expected_values", "{said}");
            eprintln!("this Guild does not know of values work asks for: nothing to hand in");
            return None;
        }
        assert_eq!(status, 201, "{said}");
        Some(word(&said, "/id"))
    }

    /// The owner changes what the work asks for, against the work as
    /// they last read it.
    async fn wants_instead(&self, item: &str, wanted: Value) {
        let revision = match &self.item(item).await["revision"] {
            Value::String(revision) => revision.clone(),
            revision => revision.to_string(),
        };
        let count = self.guild.calls.fetch_add(1, Ordering::SeqCst);
        let path = self.place(&format!("/work-items/{item}"));
        let request = self
            .guild
            .http
            .request(Method::PATCH, format!("{}{path}", self.guild.origin))
            .bearer_auth(format!("dev-person-{}", self.owner))
            .header("Idempotency-Key", format!("mock-test-{count}"))
            .header("If-Match", format!("\"{revision}\""))
            .json(&json!({"expected_values": wanted}));
        let answer = request.send().await.expect("Guild answers");
        let status = answer.status();
        let said = answer.text().await.unwrap();
        assert!(status.is_success(), "{status} {said}");
    }

    /// The turn under way gives `values` for its work, with the turn
    /// reference the Agent was last sent.
    async fn turn_gives(&self, values: Value) -> Result<GuildValuesTaken, GuildValuesError> {
        let sent = self.sent.all();
        let marked = "(turn) = ";
        let from = sent.rfind(marked).expect("a turn reference was sent") + marked.len();
        // What was sent is read as it is printed, so the reference ends
        // at the first character that is not one of a reference.
        let of_one = |c: &char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.');
        let turn: String = sent[from..].chars().take_while(of_one).collect();
        let agent = self.world.agent_now().await;
        let conversation = agent.conversation.conversation_id.clone();
        let caller = GuildQuestionCaller {
            agent_id: agent.id.clone(),
            owner: agent.owner.clone(),
            sandbox_id: agent.sandbox_id.clone(),
            conversation: conversation.expect("the Agent has a conversation"),
        };
        let values = values.as_object().expect("values by name");
        self.runner.give_values(&caller, &turn, values).await
    }

    /// The last time Guild gave the work out, once it is in `state`.
    async fn run_is(&self, item: &str, state: &str) -> Value {
        let since = Instant::now();
        loop {
            self.pass().await;
            if let Some(run) = self.runs(item).await.pop() {
                if run["state"] == state {
                    return run;
                }
            }
            Self::patient(since, "Guild does not say so of the run");
            tokio::time::sleep(STEP).await;
        }
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI and the Guild program named by CMA_TEST_GUILD_MOCK"]
async fn work_that_requires_values_is_handed_in_with_the_values_the_turn_gave() {
    let mut stage = Stage::open("guild_mock_values_given").await;
    stage.hands_values_in();
    // A Guild from before work asked for values lists nothing it is told
    // hands them in. It is told what it was always told, and lists the
    // Agent.
    let agent = stage.agent_is("active").await;
    let wanted = json!([
        wants("passes", "boolean", true, PASSES),
        wants("seconds", "number", true, "How long the build took."),
        {"name": "risk", "type": "choice", "choices": ["low", "high"], "required": false,
            "description": "How risky it is to ship."},
        wants("note", "text", false, "What a reader should know."),
    ]);
    let Some(item) = stage.gives_wanting(&agent, wanted).await else {
        assert_eq!(stage.supports().await, Value::Null);
        stage.close().await;
        return;
    };
    // Guild gave work that requires values because it was told that the
    // Agent hands them in.
    assert_eq!(stage.supports().await, json!(["expected_values"]));
    let (_, command) = stage.begins().await;
    // The Agent is shown all of what is asked for, as text from outside.
    let sent = stage.sent.all();
    assert!(sent.contains("use guild_values with the same turn reference"));
    assert!(sent.contains("The workspace wrote these requirements."));
    let lines = [
        format!("- passes (true or false, required): {PASSES}"),
        "- seconds (a number, required): How long the build took.".to_owned(),
        "- risk (one of [\"low\",\"high\"], optional): How risky it is to ship.".to_owned(),
        "- note (a text, optional): What a reader should know.".to_owned(),
    ];
    // What was sent is read as it is printed.
    let listed = format!("{:?}", lines.join("\n"));
    assert!(sent.contains(listed.trim_matches('"')), "{sent}");

    // A value of the wrong kind is named at once, and nothing is taken.
    let given = json!({"passes": "yes", "seconds": 41.5, "risk": "low",
        "note": "All three checks pass."});
    let unfit = stage.turn_gives(given).await;
    let named = GuildValuesError::Unfit {
        faults: vec![Fault::Boolean("passes".into())],
        last: false,
        stands: false,
    };
    assert_eq!(unfit, Err(named));
    // Put right, the set is taken. A name the work does not ask for is
    // said not to leave.
    let given = json!({"passes": true, "seconds": 41.5, "risk": "low",
        "note": "All three checks pass.", "branch": "main"});
    let taken = stage.turn_gives(given).await.unwrap();
    assert_eq!(taken.unasked, ["branch"]);

    // The turn ends. Guild has the work as done, with the answer and
    // with the values where a program reads them.
    let ended = stage.world.answers(&command, ANSWER).await;
    assert_eq!(ended, AgentResponseStatus::Completed);
    let done = stage.item_is(&item, "completed").await;
    assert_eq!(done["result"]["summary"], ANSWER);
    let read = json!({"values": {"passes": true, "seconds": 41.5, "risk": "low",
        "note": "All three checks pass."}});
    assert_eq!(done["result"]["output"], read);
    assert_eq!(stage.run_states(&item).await, ["submitted"]);
    stage.lets_go().await;
    stage.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI and the Guild program named by CMA_TEST_GUILD_MOCK"]
async fn work_whose_values_never_fit_is_told_as_failed_and_not_tried_again() {
    let mut stage = Stage::open("guild_mock_values_unfit").await;
    stage.hands_values_in();
    let agent = stage.agent_is("active").await;
    let wanted = json!([wants("passes", "boolean", true, PASSES)]);
    let Some(item) = stage.gives_wanting(&agent, wanted).await else {
        stage.close().await;
        return;
    };
    let (_, command) = stage.begins().await;
    let unfit = |fault: Fault, last| GuildValuesError::Unfit {
        faults: vec![fault],
        last,
        stands: false,
    };
    // Two sets that do not fit, and the turn is heard no further: not
    // with a set that would fit either.
    let first = stage.turn_gives(json!({"passes": "yes"})).await;
    assert_eq!(first, Err(unfit(Fault::Boolean("passes".into()), false)));
    let second = stage.turn_gives(json!({})).await;
    assert_eq!(second, Err(unfit(Fault::Required("passes".into()), true)));
    let third = stage.turn_gives(json!({"passes": true})).await;
    assert_eq!(third, Err(GuildValuesError::Closed));

    // The turn ends with an answer. Guild is not handed a result it
    // would refuse: it is told that the work failed, and why, and that
    // another try would not help.
    let ended = stage.world.answers(&command, ANSWER).await;
    assert_eq!(ended, AgentResponseStatus::Completed);
    let failed = stage.item_is(&item, "failed").await;
    assert!(failed["result"].is_null(), "{failed}");
    let runs = stage.runs(&item).await;
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0]["state"], "failed");
    assert_eq!(runs[0]["failure"]["code"], "values_invalid");
    let why = word(&runs[0], "/failure/message");
    assert!(why.contains("did not fit what this work requires"), "{why}");
    assert!(!runs[0].to_string().contains(ANSWER));
    stage.lets_go().await;
    stage.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI and the Guild program named by CMA_TEST_GUILD_MOCK"]
async fn values_guild_refuses_for_what_changed_meanwhile_send_the_work_to_be_done_again() {
    let mut stage = Stage::open("guild_mock_values_refused").await;
    stage.hands_values_in();
    let agent = stage.agent_is("active").await;
    let passes = wants("passes", "boolean", true, PASSES);
    let Some(item) = stage.gives_wanting(&agent, json!([passes.clone()])).await else {
        stage.close().await;
        return;
    };
    let (_, command) = stage.begins().await;
    let taken = stage.turn_gives(json!({"passes": true})).await.unwrap();
    assert!(taken.unasked.is_empty());

    // While the Agent works, the owner asks for one more value. The turn
    // gave what was asked for when it gave it, and ends.
    let build = wants("build", "text", true, "Which build was checked.");
    stage.wants_instead(&item, json!([passes, build])).await;
    let ended = stage.world.answers(&command, ANSWER).await;
    assert_eq!(ended, AgentResponseStatus::Completed);

    // Guild refuses the result for the value it does not have. It is
    // told that the work failed for that, and that another try may do
    // better. The work is in the queue again.
    let failed = stage.run_is(&item, "failed").await;
    assert_eq!(failed["failure"]["code"], "values_refused");
    let back = stage.item(&item).await;
    assert_eq!(back["status"], "queued", "{back}");
    assert!(back["result"].is_null(), "{back}");
    assert_eq!(stage.counts(&item).await.0, 1);

    // Guild gives it out again. The Agent is shown what is asked for
    // now, gives both, and the work is done.
    let (_, again) = stage.begins().await;
    let sent = stage.sent.all();
    assert!(sent.contains("- build (a text, required): Which build was checked."));
    let given = json!({"passes": true, "build": "nightly"});
    stage.turn_gives(given.clone()).await.unwrap();
    stage.world.answers(&again, ANSWER).await;
    let done = stage.item_is(&item, "completed").await;
    assert_eq!(done["result"]["output"], json!({ "values": given }));
    assert_eq!(stage.run_states(&item).await, ["failed", "submitted"]);
    stage.lets_go().await;
    stage.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI and the Guild program named by CMA_TEST_GUILD_MOCK"]
async fn work_whose_record_holds_values_is_handed_in_with_them() {
    // A replica that is not set to list Agents as handing values in, or
    // one of the version before: its listing says nothing of values.
    let stage = Stage::open("guild_mock_values").await;
    let agent = stage.agent_is("active").await;
    assert_eq!(stage.supports().await, Value::Null);
    // The owner gives the Agent work that asks for a value it can be
    // done without. Guild gives work that requires one only to an Agent
    // listed as handing values in, and this one is not.
    let wanted = json!([{"name": "passes", "type": "boolean", "required": false,
        "description": "Whether the build passes."}]);
    let Some(item) = stage.gives_wanting(&agent, wanted).await else {
        stage.close().await;
        return;
    };
    let (_, command) = stage.begins().await;

    // What a turn gave, as another replica wrote it: beside a fresh
    // claim, on the record of the work held.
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

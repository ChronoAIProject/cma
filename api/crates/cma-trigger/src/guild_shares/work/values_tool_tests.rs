use super::*;
use crate::guild_shares::work::{
    runs::{GuildRunEnd, GuildRunEnding},
    GuildQuestionTool, GuildValueFault as Fault, GuildValueKind, GuildValues,
    GuildValuesError as Error, GuildValuesTaken, GuildValuesTool, GuildWantedAnswer,
    GuildWantedValue,
};
use layer2_core::SandboxId;
use serde_json::{json, Value};

fn agent() -> GuildQuestionCaller {
    GuildQuestionCaller {
        agent_id: AgentId(AGENT.into()),
        owner: SubjectId::new(OWNER),
        sandbox_id: SandboxId("sbx_one".into()),
        conversation: "same".into(),
    }
}

fn want(name: &str, kind: GuildValueKind, required: bool) -> GuildWantedValue {
    let choices = match kind {
        GuildValueKind::Choice => vec!["low".to_owned(), "high".to_owned()],
        _ => Vec::new(),
    };
    GuildWantedValue {
        name: name.into(),
        kind,
        choices,
        required,
        description: "What the workspace says it means.".into(),
    }
}

fn wanted() -> Vec<GuildWantedValue> {
    vec![
        want("amount", GuildValueKind::Number, true),
        want("why", GuildValueKind::Text, true),
        want("paid", GuildValueKind::Boolean, false),
        want("risk", GuildValueKind::Choice, false),
    ]
}

/// A set that fits, in the order the workspace lists the values.
fn good() -> Value {
    json!({"amount": 4.5, "why": "Late", "paid": true, "risk": "low"})
}

fn done_with(values: &Value) -> String {
    format!("{} values={values}", done(ANSWER, "7/9"))
}

fn unfit(faults: &[Fault], last: bool, stands: bool) -> Result<GuildValuesTaken, Error> {
    Err(Error::Unfit {
        faults: faults.to_vec(),
        last,
        stands,
    })
}

impl World {
    /// The Agent is at work on work that asks for `wanted`.
    async fn asked_for(wanted: Vec<GuildWantedValue>) -> Self {
        let world = Self::working().await;
        world.asks_for(GuildWantedAnswer::Listed(wanted));
        world
    }

    fn asks_for(&self, answer: GuildWantedAnswer) {
        *self.desk.wanted.lock().unwrap() = Some(answer);
    }

    async fn turn(&self) -> String {
        let run = self.rows.get(&self.share).await.unwrap().unwrap();
        run.question_reference()
    }

    async fn gives(&self, values: Value) -> Result<GuildValuesTaken, Error> {
        let turn = self.turn().await;
        let values = values.as_object().unwrap();
        self.runner().give_values(&agent(), &turn, values).await
    }

    async fn kept(&self) -> Option<GuildValues> {
        self.rows.get(&self.share).await.unwrap().unwrap().values
    }

    /// What the workspace is told when the turn ends by itself. The
    /// times it was asked before that what it asks for are left out.
    async fn told(&self) -> Vec<String> {
        let mut heard = self.ends().await;
        heard.retain(|asked| asked != "wanted");
        heard
    }
}

#[tokio::test]
async fn values_a_turn_gives_leave_with_its_answer_and_only_those_asked_for() {
    let w = World::asked_for(wanted()).await;
    let mut given = good();
    given["more"] = json!("nobody asked");
    let taken = w.gives(given).await.unwrap();
    assert_eq!(taken.unasked, ["more"]);
    assert_eq!(w.desk.heard(), ["wanted"]);
    let kept = w.kept().await.unwrap();
    assert_eq!((kept.required, kept.unfit, kept.withheld), (true, 0, false));
    let taken: Value = serde_json::from_str(kept.taken.as_deref().unwrap()).unwrap();
    assert_eq!(taken, good());
    // Only the text was looked through: nothing else of the set is the
    // Agent's own words.
    assert_eq!(*w.screen.seen.lock().unwrap(), 1);
    let run = w.rows.get(&w.share).await.unwrap().unwrap();
    assert!(!format!("{run:?}").contains("Late"));

    // A set given later stands in place of the one before.
    let mut later = good();
    later["amount"] = json!(7);
    later["risk"] = Value::Null;
    assert_eq!(
        w.gives(later.clone()).await,
        Ok(GuildValuesTaken::default())
    );
    assert_eq!(w.desk.heard(), ["wanted"]);
    assert_eq!(w.told().await, [done_with(&later)]);
    assert!(w.rows.is_empty());
}

#[tokio::test]
async fn a_set_that_does_not_fit_is_said_to_be_so_and_may_be_put_right_once() {
    let w = World::asked_for(wanted()).await;
    let mut wrong = good();
    wrong["amount"] = json!("4.5");
    wrong["risk"] = json!("Low");
    let faults = [Fault::Number("amount".into()), Fault::Choice("risk".into())];
    assert_eq!(w.gives(wrong.clone()).await, unfit(&faults, false, false));
    let kept = w.kept().await.unwrap();
    assert_eq!((kept.taken, kept.unfit, kept.withheld), (None, 1, false));
    assert_eq!(w.gives(good()).await, Ok(GuildValuesTaken::default()));
    assert_eq!(w.told().await, [done_with(&good())]);

    // Put wrong again, no further set is taken, and the workspace is not
    // asked again what it asks for. The work is done and owes a value:
    // doing it again would repeat what was done.
    let w = World::asked_for(wanted()).await;
    assert_eq!(w.gives(wrong.clone()).await, unfit(&faults, false, false));
    assert_eq!(w.gives(wrong.clone()).await, unfit(&faults, true, false));
    assert_eq!(w.gives(good()).await, Err(Error::Closed));
    assert_eq!(w.desk.heard(), ["wanted"; 2]);
    assert_eq!(w.told().await, [failed(ending::VALUES_INVALID, false)]);
    assert!(w.rows.is_empty());

    // A set that was taken stands whatever is given after it.
    let w = World::asked_for(wanted()).await;
    assert_eq!(w.gives(good()).await, Ok(GuildValuesTaken::default()));
    assert_eq!(w.gives(wrong.clone()).await, unfit(&faults, false, true));
    assert_eq!(w.gives(wrong).await, unfit(&faults, true, true));
    assert_eq!(w.told().await, [done_with(&good())]);
}

#[tokio::test]
async fn finished_work_that_owes_a_value_is_told_as_failed_and_why() {
    // One set that did not fit, and the turn ended without another. The
    // next attempt may do better.
    let w = World::asked_for(wanted()).await;
    let required = [
        Fault::Required("amount".into()),
        Fault::Required("why".into()),
    ];
    assert_eq!(w.gives(json!({})).await, unfit(&required, false, false));
    assert_eq!(w.told().await, [failed(ending::VALUES_MISSING, true)]);

    // The workspace can do without every value it asks for. What did not
    // fit costs the work nothing, and its answer leaves alone.
    let optional: Vec<_> = wanted().into_iter().skip(2).collect();
    let w = World::asked_for(optional).await;
    let wrong = [Fault::Boolean("paid".into())];
    assert_eq!(
        w.gives(json!({"paid": "yes"})).await,
        unfit(&wrong, false, false)
    );
    assert_eq!(
        w.gives(json!({"paid": 1})).await,
        unfit(&wrong, true, false)
    );
    assert_eq!(w.told().await, [done(ANSWER, "7/9")]);

    // The turn gave nothing, and the workspace says that it takes no
    // result without a value. That is told under a new key.
    let w = World::working().await;
    w.desk.ends(GuildEndAnswer::Unvalued);
    let told = [done(ANSWER, "7/9"), failed(ending::VALUES_MISSING, true)];
    assert_eq!(w.told().await, told);
    let keys = w.desk.keys();
    assert_ne!(keys[keys.len() - 2], keys[keys.len() - 1]);
    assert!(w.rows.is_empty());

    // The turn gave what fitted what the workspace asked for then, and
    // the workspace asks for something else by now.
    let w = World::asked_for(wanted()).await;
    w.gives(good()).await.unwrap();
    w.desk.ends(GuildEndAnswer::Unvalued);
    let told = [done_with(&good()), failed(ending::VALUES_REFUSED, true)];
    assert_eq!(w.told().await, told);
    assert!(w.rows.is_empty());
}

#[tokio::test]
async fn a_value_that_looks_like_a_credential_does_not_leave_changed_or_at_all() {
    let w = World::asked_for(wanted()).await;
    let mut leaking = good();
    leaking["why"] = json!("Because of the hidden key");
    let found = [Fault::Credential("why".into())];
    assert_eq!(w.gives(leaking.clone()).await, unfit(&found, false, false));
    let kept = w.kept().await.unwrap();
    assert_eq!((kept.taken, kept.unfit, kept.withheld), (None, 1, true));
    assert_eq!(w.told().await, [failed(ending::VALUES_WITHHELD, false)]);

    // Taken out by the Agent, the set is taken, and nothing says any
    // more that one was kept back.
    let w = World::asked_for(wanted()).await;
    assert_eq!(w.gives(leaking.clone()).await, unfit(&found, false, false));
    assert_eq!(w.gives(good()).await, Ok(GuildValuesTaken::default()));
    assert!(!w.kept().await.unwrap().withheld);
    assert_eq!(w.told().await, [done_with(&good())]);

    // A set that cannot be looked through is not taken, and is not held
    // against the turn's tries.
    let w = World::asked_for(wanted()).await;
    *w.screen.down.lock().unwrap() = true;
    let unseen = Err(Error::Screen { stands: false });
    assert_eq!(w.gives(good()).await, unseen);
    assert_eq!(w.gives(good()).await, unseen);
    let kept = w.kept().await.unwrap();
    assert_eq!(
        (kept.taken.clone(), kept.unfit, kept.withheld),
        (None, 0, true)
    );
    *w.screen.down.lock().unwrap() = false;
    assert_eq!(w.gives(good()).await, Ok(GuildValuesTaken::default()));
    *w.screen.down.lock().unwrap() = true;
    assert_eq!(w.gives(good()).await, Err(Error::Screen { stands: true }));
    // The answer cannot be looked through either. What was taken before
    // leaves with the words that stand in for it.
    let told = w.told().await;
    assert_eq!(told.len(), 1);
    assert!(told[0].starts_with("end done 7/9 The Agent finished this work."));
    assert!(told[0].ends_with(&format!(" values={}", good())));

    // A value of a kind this version does not know is looked through
    // with all its parts.
    let other = vec![want("when", GuildValueKind::Other("date".into()), true)];
    let w = World::asked_for(other).await;
    let found = [Fault::Credential("when".into())];
    let nested = json!({"when": {"day": ["the hidden one"]}});
    assert_eq!(w.gives(nested).await, unfit(&found, false, false));
    assert_eq!(
        w.gives(json!({"when": 3})).await,
        Ok(GuildValuesTaken::default())
    );
    assert_eq!(*w.screen.seen.lock().unwrap(), 1);
}

#[tokio::test]
async fn values_are_taken_only_from_the_turn_that_does_the_work_they_are_asked_with() {
    // Before the turn began, by another Agent, under another reference,
    // and once the owner's permission has ended.
    let w = World::started().await;
    w.asks_for(GuildWantedAnswer::Listed(wanted()));
    assert_eq!(w.gives(good()).await, Err(Error::OutsideTurn));
    w.launches.begins();
    let (runner, turn) = (w.runner(), w.turn().await);
    let values = good();
    let values = values.as_object().unwrap();
    let mut other = agent();
    other.agent_id = AgentId("agt_else".into());
    let given = runner.give_values(&other, &turn, values).await;
    assert_eq!(given, Err(Error::OutsideTurn));
    let (same, another) = (agent(), format!("{turn}0"));
    let given = runner.give_values(&same, &another, values).await;
    assert_eq!(given, Err(Error::OutsideTurn));
    w.launches.change(|outcome| outcome.grant_ended = true);
    assert_eq!(w.gives(good()).await, Err(Error::GrantEnded));
    w.launches.change(|outcome| outcome.grant_ended = false);
    assert!(w.desk.heard().is_empty());
    assert_eq!(w.kept().await, None);

    // The workspace asks for nothing, cannot be read, lists what cannot
    // be given by name, or no longer lets the Agent read the work.
    w.asks_for(GuildWantedAnswer::Listed(Vec::new()));
    assert_eq!(w.gives(good()).await, Err(Error::NotWanted));
    w.asks_for(GuildWantedAnswer::Later);
    assert_eq!(w.gives(good()).await, Err(Error::Unavailable));
    let odd = vec![want("two words", GuildValueKind::Text, true)];
    w.asks_for(GuildWantedAnswer::Listed(odd));
    assert_eq!(w.gives(good()).await, Err(Error::Unavailable));
    w.asks_for(GuildWantedAnswer::Over);
    assert_eq!(w.gives(good()).await, Err(Error::Lost));
    // None of that is held against the turn, and nothing was written.
    assert_eq!(w.kept().await, None);

    // Each set is held against what the workspace asks for at the time.
    w.asks_for(GuildWantedAnswer::Listed(wanted()));
    assert_eq!(w.gives(good()).await, Ok(GuildValuesTaken::default()));
    let mut more = wanted();
    more.push(want("when", GuildValueKind::Other("date".into()), true));
    w.asks_for(GuildWantedAnswer::Listed(more));
    let missing = [Fault::Required("when".into())];
    assert_eq!(w.gives(good()).await, unfit(&missing, false, true));

    // A turn that put a question gives its values in the turn after the
    // answer. What it gave before the question goes with the record.
    assert_eq!(runner.ask_question(&agent(), &turn, "Which?").await, Ok(()));
    assert_eq!(w.gives(good()).await, Err(Error::Asked));
    w.finished();
    w.pass(10).await;
    assert_eq!(w.desk.heard().last().unwrap(), "pause ask_one 7/9");
    assert!(w.rows.is_empty());
}

#[tokio::test]
async fn a_round_that_read_the_record_before_the_values_cannot_end_the_work_without_them() {
    let w = World::asked_for(wanted()).await;
    w.rows.advance(5);
    // A round takes the record up, and the turn gives its values and
    // ends before that round writes anything.
    let stale = w.rows.claim().await.unwrap().unwrap();
    assert_eq!(w.gives(good()).await, Ok(GuildValuesTaken::default()));
    let ending = GuildRunEnding {
        key: "stale".into(),
        end: GuildRunEnd::Done { withheld: false },
        tokens: None,
    };
    let finishing = GuildRunChange::Finishing(ending);
    assert_eq!(w.rows.change(&stale, &finishing).await, Ok(false));
    assert_eq!(w.rows.rest(&stale, PAUSE, false).await, Ok(false));
    assert_eq!(w.told().await, [done_with(&good())]);

    // Two calls of one turn that read the same record: the second is to
    // be made again, and what the first counted stands.
    let w = World::asked_for(wanted()).await;
    let read = w.rows.get(&w.share).await.unwrap().unwrap();
    let counted = GuildValues {
        required: true,
        unfit: 1,
        ..GuildValues::default()
    };
    assert!(w
        .rows
        .record_values(&read, &counted)
        .await
        .unwrap()
        .is_some());
    let over = GuildValues {
        taken: Some("{}".into()),
        ..GuildValues::default()
    };
    assert_eq!(w.rows.record_values(&read, &over).await, Ok(None));
    assert_eq!(w.kept().await, Some(counted));
}

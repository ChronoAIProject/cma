use super::*;
use crate::guild_shares::work::{
    runs::{GuildRunEnd, GuildRunEnding},
    GuildValues,
};

/// A set a turn gave, as it is kept and as it leaves.
const TAKEN: &str = r#"{"amount":4.5,"why":"Late"}"#;

fn kept(taken: Option<&str>, unfit: u32, withheld: bool) -> GuildValues {
    GuildValues {
        required: true,
        taken: taken.map(str::to_owned),
        unfit,
        withheld,
    }
}

fn done_with(answer: &str, values: &str) -> String {
    format!("{} values={values}", done(answer, "7/9"))
}

impl World {
    /// The Agent is at work, and its turn gave `values`: written to the
    /// record as a version that takes values from a turn writes them.
    async fn given(values: GuildValues) -> Self {
        let world = Self::working().await;
        world.rows.give_values(&world.share, values);
        world
    }

    /// The turn ends by itself, and what the workspace is told then.
    async fn ends(&self) -> Vec<String> {
        self.finished();
        self.pass(10).await;
        self.desk.heard()
    }
}

#[tokio::test]
async fn values_kept_with_the_record_of_work_leave_with_its_answer() {
    let w = World::given(kept(Some(TAKEN), 0, false)).await;
    assert_eq!(w.ends().await, [done_with(ANSWER, TAKEN)]);
    assert!(w.rows.is_empty());

    // A set that was taken stands whatever the turn gave after it, and
    // leaves with the words that stand in for an answer kept back.
    let w = World::given(kept(Some(TAKEN), 2, true)).await;
    *w.screen.down.lock().unwrap() = true;
    assert_eq!(w.ends().await, [done_with(ending::WITHHELD, TAKEN)]);
    assert!(w.rows.is_empty());

    // Work whose turn gave nothing the workspace has to have is told as
    // it always was: its answer alone.
    let nothing = GuildValues {
        required: false,
        ..kept(None, 2, true)
    };
    for world in [World::working().await, World::given(nothing).await] {
        assert_eq!(world.ends().await, [done(ANSWER, "7/9")]);
        assert!(world.rows.is_empty());
    }
}

#[tokio::test]
async fn finished_work_that_owes_its_workspace_a_value_is_told_as_failed_and_why() {
    let cases = [
        // The turn gave a set that did not fit and no other. Another
        // attempt may do better.
        (kept(None, 1, false), ending::VALUES_MISSING, true),
        (kept(None, 0, false), ending::VALUES_MISSING, true),
        // It used up its tries.
        (kept(None, 2, false), ending::VALUES_INVALID, false),
        (kept(None, 3, false), ending::VALUES_INVALID, false),
        // What it gave last was kept back, however often it tried.
        (kept(None, 0, true), ending::VALUES_WITHHELD, false),
        (kept(None, 2, true), ending::VALUES_WITHHELD, false),
    ];
    for (values, word, again) in cases {
        let w = World::given(values).await;
        assert_eq!(w.ends().await, [failed(word, again)]);
        // What the turn used is told with it.
        assert_eq!(
            *w.desk.used.lock().unwrap(),
            [Some(GuildTokens {
                input: 7,
                output: 9
            })]
        );
        assert!(w.rows.is_empty());
    }
    // Each word has its own sentence for the workspace's people.
    let words = [
        ending::VALUES_MISSING,
        ending::VALUES_INVALID,
        ending::VALUES_WITHHELD,
        ending::VALUES_REFUSED,
    ];
    for word in words {
        assert_ne!(
            ending::said(word),
            ending::said(ending::TURN_FAILED),
            "{word}"
        );
        assert!(ending::said(word).starts_with("The Agent finished"));
    }

    // A turn that did not finish is told by how it ended, whatever it
    // gave before.
    let w = World::given(kept(None, 2, true)).await;
    w.launches.interrupted(w.now());
    w.turns.leave(GuildTurnAnswer::Broken, Some((7, 9)));
    w.pass(5).await;
    assert_eq!(w.desk.heard(), [failed(ending::INTERRUPTED, false)]);
    assert!(w.rows.is_empty());
}

#[tokio::test]
async fn a_result_the_workspace_refuses_for_a_value_is_told_by_what_the_turn_gave() {
    // The turn gave what fitted what the workspace asked for then. What
    // it asks for is something else by now, and the next attempt is shown
    // that. Said another way it is another telling, under a new key.
    let w = World::given(kept(Some(TAKEN), 0, false)).await;
    w.desk.ends(GuildEndAnswer::Unvalued);
    let told = [
        done_with(ANSWER, TAKEN),
        failed(ending::VALUES_REFUSED, true),
    ];
    assert_eq!(w.ends().await, told);
    let keys = w.desk.keys();
    assert_ne!(keys[keys.len() - 2], keys[keys.len() - 1]);
    assert!(w.rows.is_empty());

    // The workspace could do without a value when the turn last gave a
    // set, and cannot now.
    let optional = GuildValues {
        required: false,
        ..kept(None, 1, false)
    };
    let w = World::given(optional).await;
    w.desk.ends(GuildEndAnswer::Unvalued);
    let told = [done(ANSWER, "7/9"), failed(ending::VALUES_MISSING, true)];
    assert_eq!(w.ends().await, told);
    assert!(w.rows.is_empty());

    // Work whose turn gave nothing is told as any result the workspace
    // refuses, and is not tried again.
    let w = World::working().await;
    w.desk.ends(GuildEndAnswer::Unvalued);
    let told = [
        done(ANSWER, "7/9"),
        failed(ending::OUTPUT_INCOMPLETE, false),
    ];
    assert_eq!(w.ends().await, told);
    assert!(w.rows.is_empty());

    // Refused that way too, there is nothing else to say.
    let w = World::given(kept(Some(TAKEN), 0, false)).await;
    w.desk.always_ends(Some(GuildEndAnswer::Unvalued));
    let told = [
        done_with(ANSWER, TAKEN),
        failed(ending::VALUES_REFUSED, true),
    ];
    assert_eq!(w.ends().await, told);
    assert!(w.rows.is_empty());
}

#[tokio::test]
async fn values_stay_with_the_record_while_work_is_held_and_no_earlier_view_ends_it_without_them() {
    let w = World::working().await;
    w.rows.advance(5);
    // A round takes the record up. The turn gives its values before that
    // round writes anything, and the round writes nothing.
    let stale = w.rows.claim().await.unwrap().unwrap();
    w.rows.give_values(&w.share, kept(Some(TAKEN), 1, false));
    let ending = GuildRunEnding {
        key: "stale".into(),
        end: GuildRunEnd::Done { withheld: false },
        tokens: None,
    };
    let finishing = GuildRunChange::Finishing(ending);
    assert_eq!(w.rows.change(&stale, &finishing).await, Ok(false));
    assert_eq!(w.rows.rest(&stale, PAUSE, false).await, Ok(false));
    w.rows.release_claims();

    // The workspace goes on hearing that the work is held, and what the
    // turn gave stays where it was written.
    w.pass(KEEP_SECONDS + 5).await;
    assert!(w.desk.heard().contains(&"keep working".to_owned()));
    let run = w.rows.get(&w.share).await.unwrap().unwrap();
    assert_eq!(run.values, Some(kept(Some(TAKEN), 1, false)));
    // None of it is shown where a record is.
    assert!(!format!("{run:?}").contains("Late"));
    assert_eq!(w.ends().await, [done_with(ANSWER, TAKEN)]);
    assert!(w.rows.is_empty());
}

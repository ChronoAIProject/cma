use super::*;
use crate::guild_shares::work::{
    GuildQuestion, GuildQuestionCaller, GuildQuestionError as Error, GuildQuestionReply as Reply,
    GuildQuestionState, GuildQuestionTool, GuildReplied, GuildTaskReply,
};
use layer2_core::SandboxId;

fn caller() -> GuildQuestionCaller {
    GuildQuestionCaller {
        agent_id: AgentId(AGENT.into()),
        owner: SubjectId::new(OWNER),
        sandbox_id: SandboxId("sbx_one".into()),
        conversation: "same".into(),
    }
}

impl World {
    async fn reference(&self) -> String {
        self.rows
            .get(&self.share)
            .await
            .unwrap()
            .unwrap()
            .question_reference()
    }

    pub(super) async fn question(&self, text: &str) -> Result<(), Error> {
        self.runner()
            .ask_question(&caller(), &self.reference().await, text)
            .await
    }
}

#[tokio::test]
async fn guild_question_binds_the_agent_turn_grant_and_ticket() {
    let w = World::started().await;
    assert_eq!(w.question("Which?").await, Err(Error::OutsideTurn));
    w.launches.begins();
    let reference = w.reference().await;
    let runner = w.runner();
    let mut other = caller();
    other.agent_id = AgentId("agt_else".into());
    assert_eq!(
        runner.ask_question(&other, &reference, "Which?").await,
        Err(Error::OutsideTurn)
    );
    other = caller();
    other.owner = SubjectId::new("other");
    assert_eq!(
        runner.ask_question(&other, &reference, "Which?").await,
        Err(Error::OutsideTurn)
    );
    assert_eq!(
        runner
            .ask_question(&caller(), &format!("{reference}0"), "Which?")
            .await,
        Err(Error::OutsideTurn)
    );
    w.launches.change(|o| o.record.turn_sequence = Some(2));
    assert_eq!(
        w.question("Owner conversation").await,
        Err(Error::OutsideTurn)
    );
    w.launches.begins();
    w.launches.change(|o| o.grant_ended = true);
    assert_eq!(w.question("Which?").await, Err(Error::GrantEnded));
    w.launches.change(|o| o.grant_ended = false);
    w.launches.stopped_for(GuildLaunchStopReason::Withdrawn);
    assert_eq!(w.question("Which?").await, Err(Error::OutsideTurn));
    w.finished();
    assert_eq!(
        w.question("Owner conversation").await,
        Err(Error::OutsideTurn)
    );
    assert!(w.desk.heard().is_empty());
    assert_eq!(*w.screen.seen.lock().unwrap(), 0);
}

#[tokio::test]
async fn guild_question_screens_once_and_survives_restart_through_pause_and_reoffer() {
    let w = World::working().await;
    assert_eq!(w.question("Which hidden build?").await, Ok(()));
    assert_eq!(w.question("Which hidden build?").await, Ok(()));
    assert_eq!(w.question("Another?").await, Err(Error::Conflict));
    assert_eq!(w.desk.heard(), ["ask Which [REDACTED] build?"]);
    assert_eq!(*w.screen.seen.lock().unwrap(), 1);
    w.pass(10).await;
    assert!(w.desk.heard().is_empty());
    w.finished();
    w.desk.ends(GuildEndAnswer::Later(None));
    w.pass(5).await;
    assert_eq!(w.phase().await, Some(GuildRunPhase::Finishing));
    w.pass(10).await;
    assert_eq!(w.desk.heard(), ["pause ask_one 7/9"; 2]);
    let keys = w.desk.keys();
    assert_eq!(keys[keys.len() - 2], keys[keys.len() - 1]);
    assert!(w.rows.is_empty());
    assert_eq!(*w.screen.seen.lock().unwrap(), 1);

    let mut next = task();
    next.replies.push(GuildTaskReply {
        replied: GuildReplied::Answered,
        asked: Some("Which build?".into()),
        said: "Build nine.".into(),
    });
    w.desk.takes(GuildTakeAnswer::Taken {
        hold: GuildRunHold {
            run_id: "run_two".into(),
            fence: 8,
        },
        task: Box::new(next),
    });
    w.offer().await.unwrap();
    assert_eq!(w.round().await.started, 1);
    let commands = w.launches.commands.lock().unwrap();
    assert_eq!(commands.len(), 2);
    assert!(commands[1]
        .1
        .contains("Question: Which build?\nAnswer: Build nine."));
    assert_eq!(
        w.launches.records.lock().unwrap()["run_two"]
            .record
            .agent_id,
        caller().agent_id
    );
}

#[tokio::test]
async fn guild_question_ambiguous_post_replays_identical_request_without_a_result() {
    let w = World::working().await;
    w.desk
        .questions
        .lock()
        .unwrap()
        .push_back(Reply::Later(None));
    assert_eq!(w.question("Which?").await, Err(Error::Pending));
    assert_eq!(w.question("Which?").await, Err(Error::Pending));
    assert_eq!(w.desk.heard(), ["ask Which?"]);
    let run = w.rows.get(&w.share).await.unwrap().unwrap();
    assert!(!format!("{run:?}").contains("Which?"));
    w.finished();
    w.turns.leave(GuildTurnAnswer::Broken, Some((7, 9)));
    w.pass(15).await;
    assert_eq!(w.desk.heard(), ["ask Which?", "pause ask_one 7/9"]);
    let keys = w.desk.keys();
    assert_eq!(keys[1], keys[2]);
    assert_ne!(keys[2], keys[3]);
    assert!(w.rows.is_empty());
}

#[tokio::test]
async fn guild_question_failures_release_instead_of_submitting() {
    for (answer, error) in [
        (Reply::Limit, Error::Limit),
        (Reply::Refused, Error::Refused),
        (Reply::Refused, Error::Screen),
    ] {
        let w = World::working().await;
        *w.screen.down.lock().unwrap() = error == Error::Screen;
        w.desk.questions.lock().unwrap().push_back(answer);
        assert_eq!(w.question("Which?").await, Err(error));
        assert_eq!(w.question("Which?").await, Err(error));
        let calls = w.desk.heard();
        assert_eq!(calls.len(), usize::from(error != Error::Screen));
        w.finished();
        w.pass(10).await;
        assert_eq!(w.desk.heard(), [given_back(ending::QUESTION_FAILED, true)]);
        assert!(w.rows.is_empty());
    }
}

#[tokio::test]
async fn guild_question_lost_or_revoked_work_never_publishes_a_result() {
    let w = World::working().await;
    w.desk.questions.lock().unwrap().push_back(Reply::Over);
    assert_eq!(w.question("Which?").await, Err(Error::Lost));
    w.pass(10).await;
    assert_eq!(
        w.launches.stops.lock().unwrap().as_slice(),
        [GuildLaunchStopReason::Withdrawn]
    );
    w.finished();
    *w.desk.stopped.lock().unwrap() = Some(true);
    w.pass(10).await;
    assert_eq!(w.desk.heard(), ["ask Which?"]);
    assert!(w.rows.is_empty());

    let w = World::working().await;
    w.desk
        .questions
        .lock()
        .unwrap()
        .push_back(Reply::Later(None));
    assert_eq!(w.question("Which?").await, Err(Error::Pending));
    w.launches.change(|o| o.grant_ended = true);
    w.finished();
    w.pass(10).await;
    assert_eq!(
        w.desk.heard(),
        [
            "ask Which?".to_owned(),
            given_back(ending::GRANT_ENDED, false)
        ]
    );
}

#[tokio::test]
async fn guild_question_reoffered_with_an_open_ask_waits_without_another_turn() {
    let w = World::new();
    let mut task = task();
    task.open_question = Some("ask_one".into());
    w.desk.takes(GuildTakeAnswer::Taken {
        hold: hold(),
        task: Box::new(task),
    });
    w.offer().await.unwrap();
    assert_eq!(w.round().await.started, 0);
    assert!(w.launches.commands.lock().unwrap().is_empty());
    assert_eq!(w.desk.heard(), ["take", "pause ask_one -"]);
}

#[tokio::test]
async fn guild_question_reservation_fences_stale_workers_and_expires_on_rollback() {
    let w = World::working().await;
    w.rows.advance(5);
    let stale = w.rows.claim().await.unwrap().unwrap();
    let q = GuildQuestion {
        renew_until: stale.held_until(),
        fingerprint: "same".into(),
        state: GuildQuestionState::Pending("screened".into()),
    };
    let (a, b) = tokio::join!(
        w.rows.reserve_question(&stale, &q),
        w.rows.reserve_question(&stale, &q)
    );
    assert_ne!(a.unwrap().is_some(), b.unwrap().is_some());
    assert!(!w.rows.change(&stale, &GuildRunChange::Lost).await.unwrap());
    assert!(!w.rows.close(&stale).await.unwrap());
    w.rows.advance(2 * HOLD_SECONDS + 1);
    assert!(w.rows.get(&w.share).await.unwrap().is_none());

    let w = World::working().await;
    w.rows.advance(HOLD_SECONDS + 1);
    assert_eq!(w.question("Late?").await, Err(Error::Lost));
    assert!(w.desk.heard().is_empty());
}

#[tokio::test]
async fn guild_question_pause_refusal_or_silence_cannot_keep_the_ticket() {
    for refusal in [true, false] {
        let w = World::working().await;
        w.question("Which?").await.unwrap();
        w.finished();
        if refusal {
            w.desk.ends(GuildEndAnswer::Refused);
        } else {
            w.desk.always_ends(Some(GuildEndAnswer::Later(None)));
        }
        w.pass(HOLD_SECONDS + 10).await;
        assert!(w.rows.is_empty());
        let calls = w.desk.heard();
        assert_eq!(calls[0], "ask Which?");
        if refusal {
            assert_eq!(calls[2], given_back(ending::QUESTION_FAILED, true));
        } else {
            assert!(calls[1..].iter().all(|call| call == "pause ask_one 7/9"));
        }
    }
}
#[tokio::test]
async fn guild_question_directions_bind_this_turn_before_untrusted_text() {
    let w = World::working().await;
    let reference = w.reference().await;
    let row = w.rows.get(&w.share).await.unwrap().unwrap();
    let commands = w.launches.commands.lock().unwrap();
    let (before, after) = commands[0].1.split_once("\n\n---").unwrap();
    assert!(before.contains("guild_ask"));
    assert!(before.contains(&reference));
    assert!(before.contains("end this turn"));
    assert!(!before.contains(&row.ask_key) && !before.contains(RUN));
    assert!(!after.contains(&reference));
}

#[tokio::test]
async fn guild_question_bounds_renewals_even_when_the_turn_never_finishes() {
    let w = World::working().await;
    w.question("Which?").await.unwrap();
    w.pass(2 * HOLD_SECONDS).await;
    assert!(!w.launches.stops.lock().unwrap().is_empty());
    let calls = w.desk.heard();
    assert!(calls.len() <= 4);
    assert!(calls
        .iter()
        .all(|call| call == "ask Which?" || call == "keep working"));
}

#[tokio::test]
async fn guild_question_revocation_refuses_the_tool_but_keeps_a_finished_reply() {
    let w = World::working().await;
    w.launches.change(|o| o.grant_ended = true);
    assert_eq!(w.question("Which?").await, Err(Error::GrantEnded));
    w.finished();
    w.pass(10).await;
    assert_eq!(w.desk.heard(), [done(ANSWER, "7/9")]);
    assert!(w.rows.is_empty());
}

#[tokio::test]
async fn guild_question_unanswered_release_does_not_renew_the_lease() {
    for revoked in [false, true] {
        let w = World::working().await;
        if revoked {
            w.question("Which?").await.unwrap();
            w.launches.change(|o| o.grant_ended = true);
        } else {
            w.desk.questions.lock().unwrap().push_back(Reply::Limit);
            assert_eq!(w.question("Which?").await, Err(Error::Limit));
        }
        w.finished();
        w.desk.always_ends(Some(GuildEndAnswer::Later(None)));
        w.pass(HOLD_SECONDS + 10).await;
        let calls = w.desk.heard();
        let reason = if revoked {
            ending::GRANT_ENDED
        } else {
            ending::QUESTION_FAILED
        };
        assert!(calls.len() > 2);
        assert!(calls[1..]
            .iter()
            .all(|call| call == &given_back(reason, !revoked)));
        assert!(w.rows.is_empty());
    }
}

#[tokio::test]
async fn guild_question_invalid_text_does_not_spend_the_question() {
    let w = World::working().await;
    for text in ["  ", "a\0b", &"é".repeat(2049)] {
        assert_eq!(w.question(text).await, Err(Error::Invalid));
    }
    assert_eq!(*w.screen.seen.lock().unwrap(), 0);
    assert!(w.desk.heard().is_empty());
    assert_eq!(w.question("Which?").await, Ok(()));
    assert_eq!(w.desk.heard(), ["ask Which?"]);
}

impl GuildRunner {
    /// Exercise the runner with the grant and share from the launch tests.
    /// The command's completion and its answer stand in for the Agent.
    pub(crate) async fn check_exhausted_start(
        service: Arc<crate::guild_shares::launch::GuildLaunchService>,
        record: GuildLaunchUse,
        state: Option<GuildQuestionState>,
    ) {
        let w = World::new();
        let mut runner = w.runner();
        runner.launches = service;
        let turns = Turns(
            Mutex::new(Err(GuildShareError::Unavailable)),
            record.agent_id.clone(),
            w.desk.question_calls.clone(),
        );
        turns.leave(GuildTurnAnswer::Whole(ANSWER.into()), Some((7, 9)));
        runner.turns = Arc::new(turns);
        let opening = GuildRunOpening {
            share_id: record.share_id.clone(),
            guild_workspace_id: WORKSPACE.into(),
            agent_ref: AGENT_REF.into(),
            work_item_id: ITEM.into(),
            ask_key: key(),
        };
        assert_eq!(record.use_key, RUN);
        assert!(w.rows.open(&opening).await.unwrap());
        let initial = w.rows.claim().await.unwrap().unwrap();
        let mut run = runner
            .changed(&initial, GuildRunChange::Taken(hold()))
            .await
            .unwrap();
        let mut expected = vec![];
        if let Some(state) = state {
            if matches!(state, GuildQuestionState::Pending(_)) {
                expected.push("ask Which?".to_string());
            }
            let q = GuildQuestion {
                renew_until: run.held_until(),
                fingerprint: "same".into(),
                state,
            };
            run = w.rows.reserve_question(&run, &q).await.unwrap().unwrap();
            expected.push("pause ask_one 7/9".to_string());
        } else {
            expected.push(done(ANSWER, "7/9"));
        }
        let outcome = GuildLaunchOutcome {
            record,
            stop: None,
            grant_ended: true,
            finish: Some(GuildLaunchFinish::Completed),
            held_up: false,
        };
        let next = runner.conclude(&run, outcome).await.unwrap();
        assert!(matches!(next, Next::Close(_)));
        assert_eq!(w.desk.heard(), expected);
    }
}

#[tokio::test]
async fn guild_question_stopped_turn_uses_the_actual_stop_reason() {
    use GuildLaunchStopReason::{ApprovalOverdue, Unreachable, Unstarted, Withdrawn};
    let approval = format!("end waiting {}", ending::said(ending::APPROVAL_OVERDUE));
    for (reason, halted, expected) in [
        (
            Unreachable,
            false,
            Some(given_back(ending::UNREACHABLE, false)),
        ),
        (ApprovalOverdue, false, Some(approval)),
        (Withdrawn, false, None),
        (
            Withdrawn,
            true,
            Some(given_back(ending::WORKSPACE_STOPPED, false)),
        ),
        (Unstarted, false, Some(failed(ending::INTERRUPTED, false))),
    ] {
        let w = World::working().await;
        w.desk
            .questions
            .lock()
            .unwrap()
            .push_back(Reply::Later(None));
        assert_eq!(w.question("Which?").await, Err(Error::Pending));
        assert_eq!(w.desk.heard(), ["ask Which?"]);
        if halted {
            w.rows.halt(WORKSPACE).await.unwrap();
        }
        w.launches.stopped_for(reason);
        w.launches.interrupted(w.now());
        w.turns.leave(GuildTurnAnswer::Broken, Some((7, 9)));
        w.pass(10).await;
        assert_eq!(
            w.desk.heard(),
            expected.into_iter().collect::<Vec<_>>(),
            "{reason:?}, halted={halted}"
        );
        assert!(w.rows.is_empty());
    }
}

#[tokio::test]
async fn question_authority_is_rechecked_after_screening_before_reservation_and_posting() {
    use QuestionCall::*;
    let w = World::working().await;
    let calls = &w.desk.question_calls;
    calls.lock().unwrap().clear();
    *w.launches.question_answers.lock().unwrap() = [true, false].into();
    assert_eq!(w.question("Which?").await, Err(Error::GrantEnded));
    assert_eq!(
        std::mem::take(&mut *calls.lock().unwrap()),
        [Active, Outcome, Permission, Screen, Prepare, Active, Outcome, Permission]
    );
    assert!(w
        .rows
        .get(&w.share)
        .await
        .unwrap()
        .unwrap()
        .question
        .is_none());
    assert!(w.desk.heard().is_empty());
    assert_eq!(w.question("Which?").await, Ok(()));
    assert_eq!(
        std::mem::take(&mut *calls.lock().unwrap()),
        [Active, Outcome, Permission, Screen, Prepare, Active, Outcome, Permission, Post]
    );
    assert!(w
        .rows
        .get(&w.share)
        .await
        .unwrap()
        .unwrap()
        .question
        .is_some());
    assert_eq!(w.desk.heard(), ["ask Which?"]);
}

//! How work under a run key came out, and the answer a key is given when
//! its work is not to be started, on the in-memory stores.
use super::*;
use crate::guild_shares::launch::{GuildLaunchFinish, GuildLaunchOutcome};

async fn outcome(launches: &Launches, key: &str) -> GuildLaunchOutcome {
    let service = launches.serving();
    let read = service.outcome(&launches.share.share_id, key).await;
    read.unwrap().unwrap()
}

#[tokio::test]
async fn how_work_came_out_is_read_from_its_record_and_its_command() {
    let launches = Launches::granted().await;
    let service = launches.serving();
    let share = &launches.share.share_id;
    // A key nothing was recorded under has no outcome.
    assert_eq!(service.outcome(share, "run-0").await, Ok(None));

    // Waiting for its turn, and then taking it: not finished, and the
    // grant stands.
    let (waiting, _) = launches.waiting("run-1").await;
    let read = outcome(&launches, "run-1").await;
    assert_eq!(read.record, waiting);
    assert_eq!(
        (read.stop, read.grant_ended, read.finish),
        (None, false, None)
    );
    let (running, _) = launches.running("run-2", 7).await;
    let read = outcome(&launches, "run-2").await;
    assert_eq!((read.record, read.finish), (running.clone(), None));

    // A record that says its work ended is not believed while its command
    // reads as unfinished: the one settled from the other.
    launches.finished(&running);
    let read = service.outcome(share, "run-2").await;
    assert_eq!(read, Err(GuildLaunchStartError::Unavailable));

    // The grant ends, and the rounds refuse the command that still waits.
    let id = &launches.grant.grant_id;
    launches.grants.end(id, Revoked).await.unwrap();
    let rounds = rounds_for(&launches, GuildLaunchPolicy::default());
    rounds.ending.round().await;
    let read = outcome(&launches, "run-1").await;
    assert_eq!(read.record.state, GuildLaunchUseState::Refused);
    assert_eq!(read.record.refusal.as_deref(), Some("authority_revoked"));
    assert!(read.grant_ended);
    let revoked = CommandFailureCode::AuthorityRevoked;
    assert_eq!(read.finish, Some(GuildLaunchFinish::Failed(Some(revoked))));
    // Reading changed nothing.
    assert_eq!(outcome(&launches, "run-1").await, read);
}

#[tokio::test]
async fn declined_work_has_its_final_answer_and_nothing_is_put_to_the_agent() {
    let launches = Launches::granted().await;
    let service = launches.serving();
    let share = &launches.share.share_id;
    let not_taken = refusal::NOT_TAKEN;
    let declined = service.decline(share, "run-1", not_taken).await.unwrap();
    assert_eq!(declined.state, GuildLaunchUseState::Refused);
    assert_eq!(declined.refusal.as_deref(), Some(not_taken));
    assert_eq!(declined.grant_id.as_ref(), Some(&launches.grant.grant_id));
    assert_eq!(
        (&declined.command_id, declined.turn_sequence),
        (&None, None)
    );
    assert_eq!(declined.settled_at.as_deref(), Some(SOON));
    assert_eq!(launches.uses.rows(), vec![declined.clone()]);
    // No command waits, and the grant counted no start.
    launches.nothing_was_queued().await;

    // The key keeps that answer. Nothing starts under it afterwards, and
    // it is not declined for another reason.
    assert_eq!(launches.admit_run("run-1").await, Ok(declined.clone()));
    let again = service
        .decline(share, "run-1", refusal::TASK_REJECTED)
        .await;
    assert_eq!(again, Ok(declined.clone()));
    assert_eq!(launches.uses.rows(), vec![declined.clone()]);
    launches.nothing_was_queued().await;
    let read = outcome(&launches, "run-1").await;
    assert_eq!(
        (read.stop, read.grant_ended, read.finish),
        (None, false, None)
    );
    assert_eq!(read.record, declined);

    // Work that was put to the Agent is not declined.
    let (waiting, _) = launches.waiting("run-2").await;
    let kept = service.decline(share, "run-2", not_taken).await;
    assert_eq!(kept, Ok(waiting));

    // Declining needs neither the launch switch nor a limit.
    let off = launches.service(GuildLaunchPolicy::default(), Arc::new(AvailableAccounts));
    let declined = off.decline(share, "run-3", not_taken).await.unwrap();
    assert_eq!(declined.refusal.as_deref(), Some(not_taken));

    // Nor a grant: the answer then stands under none, and reads as work
    // whose grant has ended.
    let bare = Launches::new().await;
    let share = &bare.share.share_id;
    let declined = bare.serving().decline(share, "run-1", not_taken).await;
    assert_eq!(declined.unwrap().grant_id, None);
    assert!(outcome(&bare, "run-1").await.grant_ended);

    // A key that could stand for nothing, and a share that is not there.
    let invalid = Err(GuildLaunchStartError::Invalid("invalid run key"));
    assert_eq!(service.decline(share, "", not_taken).await, invalid);
    assert_eq!(
        service.decline(share, "two words", not_taken).await,
        invalid
    );
    let unknown = GuildShareId::generate();
    let missing = service.decline(&unknown, "run-1", not_taken).await;
    assert_eq!(missing, Err(GuildLaunchStartError::ShareNotFound));
}

#[tokio::test]
async fn work_that_waits_behind_another_turn_of_its_agent_is_held_up() {
    let launches = Launches::granted().await;
    let (waiting, _) = launches.waiting("run-1").await;
    launches.running("run-2", 7).await;
    // The Agent is free: the work waits for nothing but its own turn.
    assert!(!outcome(&launches, "run-1").await.held_up);

    // A turn that is not this work's runs, or waits for an approval.
    for status in [AgentStatus::Working, AgentStatus::WaitingApproval] {
        launches.agent_is(status, Some(7)).await;
        let read = outcome(&launches, "run-1").await;
        assert!(read.held_up, "{status:?}");
        assert_eq!((read.record, read.finish), (waiting.clone(), None));
        // Work whose own turn began waits behind nothing, whatever runs.
        assert!(!outcome(&launches, "run-2").await.held_up);
    }
    // That turn ends, and the work that waited is next.
    launches.agent_is(AgentStatus::Ready, None).await;
    assert!(!outcome(&launches, "run-1").await.held_up);
}

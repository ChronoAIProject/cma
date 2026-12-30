//! What a workspace is told of how a share takes work, and what is done
//! when the workspace has taken a share off its list.
use super::*;
use crate::guild_shares::work::{GuildRoster, COOL_SECONDS};

const REMOVED: Option<GuildLaunchEndReason> = Some(GuildLaunchEndReason::RemovedFromWorkspace);

/// A world whose share is listed as taking work, with what was said on
/// the way there forgotten.
async fn listed() -> (World, GuildRegistrar, GuildLaunchGrant) {
    let world = World::new().await;
    let rounds = world.registrar();
    let grant = world.granted(&world.share, "grant-1").await;
    assert_eq!(rounds.round().await.listed, 1);
    assert_eq!(world.directory.heard(), [world.listed(UNNAMED)]);
    assert!(world.directory.asked().is_empty());
    (world, rounds, grant)
}

fn refused(refusal: GuildListingRefusal) -> GuildListingAnswer {
    GuildListingAnswer::Refused(refusal)
}

#[tokio::test(start_paused = true)]
async fn a_share_is_told_as_taking_work_only_where_launches_are_on() {
    let world = World::new().await;
    let share_id = &world.share.share_id;
    world.granted(&world.share, "grant-1").await;

    // Launches are off in this process. The share is listed and takes
    // no work, and nobody looks for work for it.
    let off = world.registrar_under(GuildLaunchPolicy::default());
    assert_eq!(off.round().await.listed, 1);
    assert_eq!(world.directory.heard(), [world.paused(UNNAMED)]);
    assert_eq!(world.rows.sweep().await.unwrap(), None);
    // It is looked at again before the day is out, and nothing is told
    // while nothing has changed.
    assert_eq!(world.rows.due_in(share_id), Some(600));
    world.pass(600).await;
    let round = off.round().await;
    assert_eq!((round.attended, round.listed), (1, 0));
    assert!(world.directory.heard().is_empty() && world.directory.asked().is_empty());

    // A process with launches on tells it as taking work, having asked
    // first how it stands, and has the workspace's open work looked for.
    let on = world.registrar();
    world.pass(600).await;
    assert_eq!(on.round().await.listed, 1);
    assert_eq!(world.directory.heard(), [world.listed(UNNAMED)]);
    assert_eq!(world.directory.asked(), [world.asked()]);
    assert_eq!(
        world.rows.sweep().await.unwrap().as_deref(),
        Some(WORKSPACE)
    );
    assert!(world.rows.due_in(share_id).unwrap() > 3600);
}

#[tokio::test(start_paused = true)]
async fn a_share_that_waits_after_work_it_could_not_start_takes_none_meanwhile() {
    let (world, rounds, _) = listed().await;
    let share_id = &world.share.share_id;
    world.rows.sweep().await.unwrap();
    world.rows.swept(WORKSPACE).await.unwrap();

    world.rows.cool(share_id, "run_1").await.unwrap();
    assert_eq!(rounds.round().await.listed, 1);
    assert_eq!(world.directory.heard(), [world.paused(UNNAMED)]);
    assert_eq!(world.rows.due_in(share_id), Some(COOL_SECONDS));
    world.pass(COOL_SECONDS - 1).await;
    assert_eq!(rounds.round().await.attended, 0);
    assert_eq!(world.rows.sweep().await.unwrap(), None);

    // The wait over, it takes work again, and what the workspace has
    // open is looked for at once.
    world.pass(1).await;
    assert_eq!(rounds.round().await.listed, 1);
    assert_eq!(world.directory.heard(), [world.listed(UNNAMED)]);
    assert_eq!(
        world.rows.sweep().await.unwrap().as_deref(),
        Some(WORKSPACE)
    );
}

#[tokio::test(start_paused = true)]
async fn a_share_whose_starts_for_the_day_are_used_up_takes_none_until_the_next() {
    let world = World::new().await;
    let rounds = world.registrar();
    let spent = GuildLaunchGrant {
        used_today: DAILY.into(),
        used_total: DAILY.into(),
        ..World::grant(&world.share, "grant-1")
    };
    world.grants.insert(&spent).await.unwrap();

    assert_eq!(rounds.round().await.listed, 1);
    assert_eq!(world.directory.heard(), [world.paused(UNNAMED)]);
    // The day ends fourteen hours from the hour the records stand at.
    assert_eq!(world.rows.due_in(&world.share.share_id), Some(14 * 3600));
    world.grants.set_now("2026-12-26T00:00:00Z");
    world.pass(14 * 3600).await;
    assert_eq!(rounds.round().await.listed, 1);
    assert_eq!(world.directory.heard(), [world.listed(UNNAMED)]);
}

#[tokio::test(start_paused = true)]
async fn a_share_its_workspace_took_off_the_list_has_its_grant_ended() {
    let (world, rounds, grant) = listed().await;

    // The workspace says that the Agent changed. That is a reason to
    // ask how it stands, and nothing more: it stands listed.
    world.rows.question(WORKSPACE, GUILD_AGENT).await.unwrap();
    let round = rounds.round().await;
    assert_eq!((round.attended, round.listed, round.removed), (1, 0, 0));
    assert_eq!(world.directory.asked(), [world.asked()]);
    assert!(world.directory.heard().is_empty());
    assert_eq!(world.end_of(&grant).await, None);

    // The owner left the workspace, and the workspace took the Agent
    // off its list. The grant ends for that, and nothing is told.
    world.directory.stands(GuildStanding::Removed);
    world.rows.question(WORKSPACE, GUILD_AGENT).await.unwrap();
    let round = rounds.round().await;
    assert_eq!((round.attended, round.listed, round.removed), (1, 0, 1));
    assert!(world.directory.heard().is_empty());
    assert_eq!(world.end_of(&grant).await, REMOVED);
    let row = world.row().unwrap();
    assert_eq!(
        (row.told, row.agent_ref),
        (Some(GuildTold::Withdrawn), None)
    );

    // The share is taken back like any whose grant ended, once its work
    // has stopped.
    world.pass(30).await;
    let round = rounds.round().await;
    assert_eq!((round.attended, round.withdrawn), (1, 0));
    world.stopped(&grant).await;
    world.pass(30).await;
    assert_eq!(rounds.round().await.withdrawn, 1);
    assert_eq!(world.directory.heard(), [world.withdrawn()]);
    assert_eq!(world.row(), None);

    // The owner is back in the workspace, and nothing lists the share,
    // however long the rounds go on.
    world.directory.stands(GuildStanding::Listed);
    for _ in 0..3 {
        world.pass(REFRESH_SECONDS).await;
        let round = rounds.round().await;
        assert_eq!((round.enrolled, round.attended), (0, 0));
    }
    assert!(world.directory.heard().is_empty());

    // A grant given after that does.
    world.granted(&world.share, "grant-2").await;
    assert_eq!(rounds.round().await.listed, 1);
    assert_eq!(world.directory.heard(), [world.listed(UNNAMED)]);
}

#[tokio::test(start_paused = true)]
async fn telling_a_workspace_again_never_puts_back_a_share_it_took_off_its_list() {
    // No word of the removal arrived. The day's telling asks first.
    let (world, rounds, grant) = listed().await;
    world.directory.stands(GuildStanding::Removed);
    world.pass(REFRESH_SECONDS).await;
    let round = rounds.round().await;
    assert_eq!((round.listed, round.removed), (0, 1));
    assert!(world.directory.heard().is_empty());
    assert_eq!(world.end_of(&grant).await, REMOVED);

    // So does telling it that the share takes no work for a while.
    let (world, rounds, grant) = listed().await;
    world.directory.stands(GuildStanding::Removed);
    world
        .rows
        .cool(&world.share.share_id, "run_1")
        .await
        .unwrap();
    let round = rounds.round().await;
    assert_eq!((round.listed, round.removed), (0, 1));
    assert!(world.directory.heard().is_empty());
    assert_eq!(world.end_of(&grant).await, REMOVED);

    // And telling it so because the grant has ended, when there is no
    // grant left to end.
    let (world, rounds, grant) = listed().await;
    world.directory.stands(GuildStanding::Removed);
    world.ended(&grant, GuildLaunchEndReason::Revoked).await;
    world.pass(30).await;
    let round = rounds.round().await;
    assert_eq!((round.listed, round.removed), (0, 1));
    assert!(world.directory.heard().is_empty());
    assert_eq!(
        world.end_of(&grant).await,
        Some(GuildLaunchEndReason::Revoked)
    );
}

#[tokio::test(start_paused = true)]
async fn shares_of_a_workspace_that_was_away_are_put_back_without_a_new_grant() {
    let (world, rounds, grant) = listed().await;
    let share_id = &world.share.share_id;

    // The workspace stops working with this service, which takes every
    // Agent of the service off its list. Nothing is told meanwhile.
    world.directory.stands(GuildStanding::NotConnected);
    world.rows.recheck(WORKSPACE, true).await.unwrap();
    let round = rounds.round().await;
    assert_eq!((round.listed, round.removed, round.deferred), (0, 0, 1));
    assert!(world.directory.heard().is_empty());
    let away = Some(GuildListingRefusal::NotConnected);
    assert_eq!(world.row().unwrap().refusal, away);
    assert_eq!(world.rows.due_in(share_id), Some(600));

    // It works with the service again. Nobody left, so the share goes
    // back on the list under the grant it has.
    world.directory.stands(GuildStanding::Removed);
    world.rows.recheck(WORKSPACE, true).await.unwrap();
    let round = rounds.round().await;
    assert_eq!((round.listed, round.removed), (1, 0));
    assert_eq!(world.directory.heard(), [world.listed(UNNAMED)]);
    assert_eq!(world.end_of(&grant).await, None);
    let row = world.row().unwrap();
    assert!(row.confirmed && !row.reconnected && row.refusal.is_none());

    // No word of the connection arrived this time. That the workspace
    // was away is known from what it last answered.
    world.directory.stands(GuildStanding::NotConnected);
    world.rows.question(WORKSPACE, GUILD_AGENT).await.unwrap();
    assert_eq!(rounds.round().await.deferred, 1);
    assert_eq!(world.row().unwrap().refusal, away);
    world.directory.stands(GuildStanding::Removed);
    world.pass(600).await;
    let round = rounds.round().await;
    assert_eq!((round.listed, round.removed), (1, 0));
    assert_eq!(world.directory.heard(), [world.listed(UNNAMED)]);
    assert_eq!(world.end_of(&grant).await, None);

    // Back on the list, a share the workspace takes off it is removed.
    world.rows.question(WORKSPACE, GUILD_AGENT).await.unwrap();
    let round = rounds.round().await;
    assert_eq!((round.listed, round.removed), (0, 1));
    assert_eq!(world.end_of(&grant).await, REMOVED);
}

#[tokio::test(start_paused = true)]
async fn an_owner_who_is_no_member_ends_the_grant_of_a_share_that_was_listed() {
    let world = World::new().await;
    let rounds = world.registrar();
    let grant = world.granted(&world.share, "grant-1").await;
    let no_member = GuildListingRefusal::OwnerNotMember;

    // A share that was never listed: its owner has yet to join the
    // workspace. It is asked again, and the grant stands.
    world.directory.lists(refused(no_member));
    let round = rounds.round().await;
    assert_eq!((round.removed, round.deferred), (0, 1));
    assert_eq!(world.end_of(&grant).await, None);
    world.directory.lists(GuildListingAnswer::Listed {
        agent_ref: GUILD_AGENT.into(),
    });
    world.pass(600).await;
    assert_eq!(rounds.round().await.listed, 1);
    world.directory.heard();

    // The workspace was away, and the owner left it meanwhile. Putting
    // the share back is refused for the owner's sake, which is the
    // workspace having removed it.
    world.directory.stands(GuildStanding::Removed);
    world.directory.lists(refused(no_member));
    world.rows.recheck(WORKSPACE, true).await.unwrap();
    let round = rounds.round().await;
    assert_eq!((round.listed, round.removed), (0, 1));
    assert_eq!(world.directory.heard(), [world.listed(UNNAMED)]);
    assert_eq!(world.end_of(&grant).await, REMOVED);
}

#[tokio::test(start_paused = true)]
async fn a_grant_given_after_a_removal_lists_the_share_like_one_never_listed() {
    let (world, rounds, first) = listed().await;
    world.directory.stands(GuildStanding::Removed);
    world.rows.question(WORKSPACE, GUILD_AGENT).await.unwrap();
    assert_eq!(rounds.round().await.removed, 1);
    world.directory.asked();
    world.stopped(&first).await;

    // The owner gives another grant before the share was taken back,
    // and is not in the workspace yet. The Agent reads as off the list
    // there, which says nothing now: the new grant is not ended for it,
    // however often the listing is tried.
    let second = world.granted(&world.share, "grant-2").await;
    world
        .directory
        .lists(refused(GuildListingRefusal::OwnerNotMember));
    world.pass(30).await;
    for _ in 0..2 {
        let round = rounds.round().await;
        assert_eq!((round.listed, round.removed, round.deferred), (0, 0, 1));
        assert_eq!(world.directory.heard(), [world.listed(UNNAMED)]);
        world.pass(600).await;
    }
    assert!(world.directory.asked().is_empty());
    assert_eq!(world.end_of(&second).await, None);

    // The owner joins, and the share is listed.
    world.directory.lists(GuildListingAnswer::Listed {
        agent_ref: GUILD_AGENT.into(),
    });
    assert_eq!(rounds.round().await.listed, 1);
    assert_eq!(world.end_of(&second).await, None);
}

#[tokio::test(start_paused = true)]
async fn a_workspace_that_does_not_say_how_a_share_stands_is_told_nothing() {
    let (world, rounds, grant) = listed().await;
    world.directory.stands(GuildStanding::Unknown(None));
    world.pass(REFRESH_SECONDS).await;
    let round = rounds.round().await;
    assert_eq!((round.attended, round.listed, round.deferred), (1, 0, 1));
    assert!(world.directory.heard().is_empty());
    assert_eq!(world.rows.due_in(&world.share.share_id), Some(5));
    assert_eq!(world.end_of(&grant).await, None);

    world.directory.stands(GuildStanding::Listed);
    world.pass(5).await;
    assert_eq!(rounds.round().await.listed, 1);
    assert_eq!(world.directory.heard(), [world.listed(UNNAMED)]);
}

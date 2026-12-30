//! Whether a listing says that the Agent hands in the values a workspace
//! asks for with work: as the replica that tells it is set, told again
//! where the record says otherwise, and told without to a workspace that
//! knows of no such thing.
use super::*;

impl World {
    /// The rounds of a replica set to list Agents as handing values in.
    fn valued(&self) -> GuildRegistrar {
        self.registrar().handing_in_values(true)
    }

    fn listed_valued(&self, name: &str) -> String {
        format!("{} handing in values", self.listed(name))
    }
}

#[tokio::test(start_paused = true)]
async fn a_listing_says_of_values_what_the_replica_that_tells_it_is_set_to() {
    let world = World::new().await;
    let (plain, valued) = (world.registrar(), world.valued());
    let share = &world.share.share_id;
    world.granted(&world.share, "grant-1").await;
    // A replica that is not set to lists the Agent and says nothing of
    // values.
    assert_eq!(plain.round().await.listed, 1);
    assert_eq!(world.directory.heard(), [world.listed(UNNAMED)]);
    assert!(!world.row().unwrap().told_values);

    // Nothing looks at the record before it is due, however a replica
    // is set.
    world.pass(3600).await;
    assert_eq!(valued.round().await.attended, 0);
    assert!(world.directory.heard().is_empty());

    // A replica set to say so tells the listing when it next looks at
    // the record: the workspace is asked how the Agent stands there, and
    // told. The record says what was told.
    world.rows.hasten(share).await.unwrap();
    let round = valued.round().await;
    assert_eq!((round.attended, round.listed), (1, 1));
    assert_eq!(world.directory.asked(), [world.asked()]);
    assert_eq!(world.directory.heard(), [world.listed_valued(UNNAMED)]);
    let row = world.row().unwrap();
    assert!(row.confirmed && row.told_values);
    assert_eq!(row.agent_ref.as_deref(), Some(GUILD_AGENT));

    // Looked at again by such a replica, it is not told again.
    world.rows.hasten(share).await.unwrap();
    let round = valued.round().await;
    assert_eq!((round.attended, round.listed), (1, 0));
    assert!(world.directory.heard().is_empty());

    // A replica that is not set to, as one that has not restarted yet or
    // one of the version before, tells it without when it looks.
    world.rows.hasten(share).await.unwrap();
    let round = plain.round().await;
    assert_eq!((round.attended, round.listed), (1, 1));
    assert_eq!(world.directory.heard(), [world.listed(UNNAMED)]);
    let row = world.row().unwrap();
    assert!(row.confirmed && !row.told_values);
    world.rows.hasten(share).await.unwrap();
    assert_eq!(plain.round().await.listed, 0);

    // The record says so, and the replica set to puts it back when it
    // looks next. Without anything else, that is within a day.
    world.pass(REFRESH_SECONDS).await;
    assert_eq!(valued.round().await.listed, 1);
    assert_eq!(world.directory.heard(), [world.listed_valued(UNNAMED)]);
    assert!(world.row().unwrap().told_values);
}

#[tokio::test(start_paused = true)]
async fn a_replica_that_begins_has_the_listings_that_say_otherwise_looked_at_now() {
    let world = World::new().await;
    let (plain, valued) = (world.registrar(), world.valued());
    world.granted(&world.share, "grant-1").await;
    assert_eq!(plain.round().await.listed, 1);
    assert_eq!(world.directory.heard(), [world.listed(UNNAMED)]);
    // A replica that tells what the record says begins. Nothing is due
    // for that.
    assert!(plain.catch_up().await);
    assert_eq!(plain.round().await.attended, 0);

    // One that is set to list Agents as handing values in begins. The
    // listing is looked at now and told so, and that once.
    assert!(valued.catch_up().await);
    let round = valued.round().await;
    assert_eq!((round.attended, round.listed), (1, 1));
    assert_eq!(world.directory.heard(), [world.listed_valued(UNNAMED)]);
    assert!(valued.catch_up().await);
    assert_eq!(valued.round().await.attended, 0);

    // The other way, as when the setting is taken back: the workspace
    // is told the listing without, as soon as such a replica begins.
    assert!(plain.catch_up().await);
    let round = plain.round().await;
    assert_eq!((round.attended, round.listed), (1, 1));
    assert_eq!(world.directory.heard(), [world.listed(UNNAMED)]);
    assert!(!world.row().unwrap().told_values);

    // A listing that is waiting out a failure keeps its time.
    world.directory.lists(GuildListingAnswer::Later(None));
    assert!(valued.catch_up().await);
    let round = valued.round().await;
    assert_eq!((round.attended, round.listed), (1, 0));
    let row = world.row().unwrap();
    assert!(row.attempts == 1 && row.told_values && !row.confirmed);
    assert!(plain.catch_up().await);
    assert_eq!(plain.round().await.attended, 0);

    // Records that cannot be reached are not caught up with, and the
    // replica tries again.
    world.rows.fail(true);
    assert!(!plain.catch_up().await);
    world.rows.fail(false);
    assert!(plain.catch_up().await);
}

#[tokio::test(start_paused = true)]
async fn a_workspace_that_knows_of_no_values_is_told_the_listing_without_them() {
    let world = World::new().await;
    let valued = world.valued();
    *world.directory.knows_no_values.lock().unwrap() = true;
    world.granted(&world.share, "grant-1").await;
    // Told as handing values in, the workspace lists nothing. It is told
    // what such a workspace was always told, and lists the Agent.
    let round = valued.round().await;
    assert_eq!((round.attended, round.listed), (1, 1));
    let both = [world.listed_valued(UNNAMED), world.listed(UNNAMED)];
    assert_eq!(world.directory.heard(), both);
    let row = world.row().unwrap();
    assert!(row.confirmed && !row.told_values);
    assert!(row.refusal.is_none() && row.attempts == 0);
    assert_eq!(row.agent_ref.as_deref(), Some(GUILD_AGENT));

    // It is not asked again until the listing is next told, a day on.
    world.pass(3600).await;
    assert_eq!(valued.round().await.attended, 0);
    world.pass(REFRESH_SECONDS).await;
    assert_eq!(valued.round().await.listed, 1);
    assert_eq!(world.directory.heard(), both);
    assert!(!world.row().unwrap().told_values);

    // A workspace that says the same of a listing that says nothing of
    // values is not understood, and is asked again later.
    world.directory.lists(GuildListingAnswer::NoValues);
    world.pass(REFRESH_SECONDS).await;
    let round = valued.round().await;
    assert_eq!((round.attended, round.listed), (1, 0));
    assert_eq!(world.directory.heard(), both);
    let row = world.row().unwrap();
    assert!(!row.confirmed && !row.told_values);
    assert_eq!(row.refusal, Some(GuildListingRefusal::Other));
}

#[tokio::test(start_paused = true)]
async fn a_listing_told_as_handing_values_in_that_cannot_be_told_again_stays_so_on_record() {
    let world = World::new().await;
    let rounds = world.registrar();
    let share = &world.share.share_id;
    world.granted(&world.share, "grant-1").await;
    assert_eq!(rounds.round().await.listed, 1);
    world.directory.heard();
    world.rows.told_values(share);

    // The workspaces' service does not answer when asked how the Agent
    // stands. Nothing was told, and the record says what it said.
    world.directory.stands(GuildStanding::Unknown(None));
    world.rows.hasten(share).await.unwrap();
    let round = rounds.round().await;
    assert_eq!((round.attended, round.listed), (1, 0));
    assert!(world.directory.heard().is_empty());
    assert!(world.row().unwrap().told_values);
}

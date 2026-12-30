//! A listing that another version told as one of an Agent that hands in
//! the values a workspace asks for. This version tells no listing so.
use super::*;

#[tokio::test(start_paused = true)]
async fn a_listing_told_as_handing_values_in_is_told_again_without_that() {
    let world = World::new().await;
    let rounds = world.registrar();
    let share = &world.share.share_id;
    world.granted(&world.share, "grant-1").await;
    assert_eq!(rounds.round().await.listed, 1);
    assert_eq!(world.directory.heard(), [world.listed(UNNAMED)]);
    assert!(!world.row().unwrap().told_values);

    // Looked at again with nothing changed, a listing is not told again.
    world.rows.hasten(share).await.unwrap();
    let round = rounds.round().await;
    assert_eq!((round.attended, round.listed), (1, 0));
    assert!(world.directory.heard().is_empty());

    // Another version told the workspace that the Agent hands values in.
    // Nothing looks at the record before it is due.
    world.rows.told_values(share);
    world.pass(3600).await;
    assert_eq!(rounds.round().await.attended, 0);
    assert!(world.row().unwrap().told_values);

    // Looked at, it is not the listing this version tells. The workspace
    // is asked how the Agent stands there and is told the listing again,
    // which says nothing of values.
    world.rows.hasten(share).await.unwrap();
    let round = rounds.round().await;
    assert_eq!((round.attended, round.listed), (1, 1));
    assert_eq!(world.directory.asked(), [world.asked()]);
    assert_eq!(world.directory.heard(), [world.listed(UNNAMED)]);
    let row = world.row().unwrap();
    assert!(row.confirmed && !row.told_values);
    assert_eq!(row.agent_ref.as_deref(), Some(GUILD_AGENT));

    // From then on it stands as any listing this version told.
    world.rows.hasten(share).await.unwrap();
    let round = rounds.round().await;
    assert_eq!((round.attended, round.listed), (1, 0));
    assert!(world.directory.heard().is_empty());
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

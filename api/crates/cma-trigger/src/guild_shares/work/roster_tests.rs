use super::*;
use crate::guild_shares::work::{
    GuildAvailability, GuildRegistration, GuildRegistrationStep, GuildTold,
    InMemoryGuildRegistrationStore,
};
use std::time::Duration;

const WORKSPACE: &str = "gws_alpha";
const ELSEWHERE: &str = "gws_beta";

fn share(name: &str) -> GuildShareId {
    GuildShareId(format!("gsh_{name}"))
}

/// The workspace was told of `share` with `availability`, and confirmed
/// it under the id `agent_ref`.
async fn listed(
    rows: &InMemoryGuildRegistrationStore,
    share: &GuildShareId,
    workspace: &str,
    agent_ref: &str,
    availability: GuildAvailability,
) {
    rows.enroll(share, workspace).await.unwrap();
    let claimed = rows.claim().await.unwrap().unwrap();
    assert_eq!(&claimed.share_id, share);
    let told = GuildTold::Listed { availability };
    assert!(rows.intend(&claimed, &told).await.unwrap());
    let confirmed = GuildRegistrationStep::Confirmed {
        agent_ref: agent_ref.into(),
        look_again: None,
    };
    assert!(rows.settle(&claimed, &confirmed).await.unwrap());
}

async fn row(rows: &InMemoryGuildRegistrationStore, share: &GuildShareId) -> GuildRegistration {
    rows.get(share).await.unwrap().unwrap()
}

fn unchanged() -> GuildRegistrationStep {
    GuildRegistrationStep::Unchanged { look_again: None }
}

#[tokio::test]
async fn a_share_that_could_not_start_work_waits_longer_each_time_in_a_row() {
    let rows = InMemoryGuildRegistrationStore::default();
    let one = share("one");
    listed(&rows, &one, WORKSPACE, "agt_1", GuildAvailability::Active).await;
    assert_eq!(row(&rows, &one).await.cooling, None);

    // Someone is working on the record when the share's work comes back
    // unstarted. What they then write is not written over it.
    rows.hasten(&one).await.unwrap();
    let claimed = rows.claim().await.unwrap().unwrap();
    rows.cool(&one, "run_1").await.unwrap();
    assert!(!rows.settle(&claimed, &unchanged()).await.unwrap());
    let wait = |seconds| Some(Duration::from_secs(seconds));
    assert_eq!(row(&rows, &one).await.cooling, wait(COOL_SECONDS));
    assert_eq!(rows.due_in(&one), Some(0));
    let here = rows.listed(WORKSPACE).await.unwrap();
    assert_eq!(here.len(), 1);
    assert!(here[0].cooling && here[0].agent_ref == "agt_1");

    // The same work is counted once, however often it is noted.
    rows.advance(100);
    rows.cool(&one, "run_1").await.unwrap();
    assert_eq!(row(&rows, &one).await.cooling, wait(COOL_SECONDS - 100));
    rows.advance(COOL_SECONDS - 100);
    assert_eq!(row(&rows, &one).await.cooling, None);
    assert!(!rows.listed(WORKSPACE).await.unwrap()[0].cooling);

    // The next work it cannot start costs twice the wait, and so on, up
    // to an hour.
    rows.cool(&one, "run_2").await.unwrap();
    assert_eq!(row(&rows, &one).await.cooling, wait(2 * COOL_SECONDS));
    for run in ["run_3", "run_4", "run_5", "run_6"] {
        rows.cool(&one, run).await.unwrap();
    }
    assert_eq!(row(&rows, &one).await.cooling, wait(LONGEST_COOL_SECONDS));

    // Work it did start ends the row. The wait that runs is not cut
    // short, and the next one is the shortest again.
    rows.warmed(&one).await.unwrap();
    assert_eq!(row(&rows, &one).await.cooling, wait(LONGEST_COOL_SECONDS));
    rows.advance(LONGEST_COOL_SECONDS);
    rows.cool(&one, "run_7").await.unwrap();
    assert_eq!(row(&rows, &one).await.cooling, wait(COOL_SECONDS));
    assert_eq!(cool_seconds(0), 300);
    assert_eq!(cool_seconds(3), 2400);
    assert_eq!(cool_seconds(4), 3600);
    assert_eq!(cool_seconds(u32::MAX), 3600);
}

#[tokio::test]
async fn a_workspaces_open_work_is_looked_for_by_one_replica_every_half_hour() {
    let rows = InMemoryGuildRegistrationStore::default();
    let (one, two, other) = (share("one"), share("two"), share("other"));
    listed(&rows, &one, WORKSPACE, "agt_1", GuildAvailability::Active).await;
    listed(&rows, &two, WORKSPACE, "agt_2", GuildAvailability::Paused).await;
    // A workspace none of whose shares takes work is not looked at.
    listed(&rows, &other, ELSEWHERE, "agt_3", GuildAvailability::Paused).await;

    assert_eq!(rows.sweep().await.unwrap().as_deref(), Some(WORKSPACE));
    assert_eq!(rows.sweep().await.unwrap(), None);
    // Only the shares told as taking work are matched to it.
    let here = rows.listed(WORKSPACE).await.unwrap();
    assert_eq!(here.len(), 1);
    assert_eq!(here[0].share_id, one);
    assert!(rows.listed(ELSEWHERE).await.unwrap().is_empty());

    // A look that was never finished is made again when its claim is up.
    rows.advance(SWEEP_CLAIM_SECONDS - 1);
    assert_eq!(rows.sweep().await.unwrap(), None);
    rows.advance(1);
    assert_eq!(rows.sweep().await.unwrap().as_deref(), Some(WORKSPACE));
    rows.swept(WORKSPACE).await.unwrap();
    rows.advance(SWEEP_SECONDS - 1);
    assert_eq!(rows.sweep().await.unwrap(), None);
    rows.advance(1);
    assert_eq!(rows.sweep().await.unwrap().as_deref(), Some(WORKSPACE));
    rows.swept(WORKSPACE).await.unwrap();

    // Asked for, it is made at once, and for that workspace alone.
    rows.look(ELSEWHERE).await.unwrap();
    assert_eq!(rows.sweep().await.unwrap(), None);
    rows.look(WORKSPACE).await.unwrap();
    assert_eq!(rows.sweep().await.unwrap().as_deref(), Some(WORKSPACE));
}

#[tokio::test]
async fn what_a_workspace_says_of_an_agent_stays_asked_until_a_round_read_it() {
    let rows = InMemoryGuildRegistrationStore::default();
    let (one, two) = (share("one"), share("two"));
    listed(&rows, &one, WORKSPACE, "agt_1", GuildAvailability::Active).await;
    listed(&rows, &two, WORKSPACE, "agt_2", GuildAvailability::Active).await;
    assert!(!row(&rows, &one).await.questioned());
    assert!(rows.due_in(&one).unwrap() > 0);

    // Only the share the workspace knows by that id is asked about.
    rows.question(ELSEWHERE, "agt_1").await.unwrap();
    rows.question(WORKSPACE, "agt_9").await.unwrap();
    assert!(rows.claim().await.unwrap().is_none());
    rows.question(WORKSPACE, "agt_1").await.unwrap();
    let claimed = rows.claim().await.unwrap().unwrap();
    assert!(claimed.share_id == one && claimed.questioned());
    assert!(!row(&rows, &two).await.questioned());

    // It says so again while the record is worked on. The claim stands,
    // and what was said meanwhile makes the record due at once.
    rows.question(WORKSPACE, "agt_1").await.unwrap();
    assert!(rows.settle(&claimed, &unchanged()).await.unwrap());
    assert_eq!(rows.due_in(&one), Some(0));
    let again = rows.claim().await.unwrap().unwrap();
    assert!(again.questioned() && again.hints == 2 && again.heeded == 1);
    assert!(rows.settle(&again, &unchanged()).await.unwrap());
    assert!(!row(&rows, &one).await.questioned());
    assert!(rows.due_in(&one).unwrap() > 0);

    // A step that confirms nothing leaves it asked.
    rows.question(WORKSPACE, "agt_1").await.unwrap();
    let claimed = rows.claim().await.unwrap().unwrap();
    let waiting = GuildRegistrationStep::Waiting(Duration::from_secs(30));
    assert!(rows.settle(&claimed, &waiting).await.unwrap());
    assert!(row(&rows, &one).await.questioned());
}

#[tokio::test]
async fn a_change_for_a_whole_workspace_makes_each_of_its_records_due() {
    let rows = InMemoryGuildRegistrationStore::default();
    let (one, two, other) = (share("one"), share("two"), share("other"));
    listed(&rows, &one, WORKSPACE, "agt_1", GuildAvailability::Active).await;
    listed(&rows, &two, WORKSPACE, "agt_2", GuildAvailability::Paused).await;
    listed(&rows, &other, ELSEWHERE, "agt_3", GuildAvailability::Active).await;
    for workspace in [WORKSPACE, ELSEWHERE] {
        assert_eq!(rows.sweep().await.unwrap().as_deref(), Some(workspace));
        rows.swept(workspace).await.unwrap();
    }

    // Whoever is working on a record of the workspace writes nothing
    // more, so that what it then decided is decided again.
    rows.hasten(&one).await.unwrap();
    let claimed = rows.claim().await.unwrap().unwrap();
    rows.recheck(WORKSPACE, true).await.unwrap();
    assert!(!rows.settle(&claimed, &unchanged()).await.unwrap());
    assert_eq!((rows.due_in(&one), rows.due_in(&two)), (Some(0), Some(0)));
    assert!(rows.due_in(&other).unwrap() > 0);
    assert!(row(&rows, &one).await.reconnected && row(&rows, &two).await.reconnected);
    assert!(!row(&rows, &other).await.reconnected);
    // The workspace's open work is looked for as well.
    assert_eq!(rows.sweep().await.unwrap().as_deref(), Some(WORKSPACE));

    // That the connection changed stays noted until the listing is
    // confirmed, and a change that is not of the connection notes none.
    let claimed = rows.claim().await.unwrap().unwrap();
    let waiting = GuildRegistrationStep::Waiting(Duration::from_secs(30));
    assert!(rows.settle(&claimed, &waiting).await.unwrap());
    assert!(row(&rows, &claimed.share_id).await.reconnected);
    let claimed = rows.claim().await.unwrap().unwrap();
    assert!(rows.settle(&claimed, &unchanged()).await.unwrap());
    assert!(!row(&rows, &claimed.share_id).await.reconnected);
    rows.recheck(ELSEWHERE, false).await.unwrap();
    assert_eq!(rows.due_in(&other), Some(0));
    assert!(!row(&rows, &other).await.reconnected);
}

#[tokio::test]
async fn a_share_being_taken_back_keeps_no_id_of_the_workspaces() {
    let rows = InMemoryGuildRegistrationStore::default();
    let one = share("one");
    listed(&rows, &one, WORKSPACE, "agt_1", GuildAvailability::Active).await;
    rows.hasten(&one).await.unwrap();
    let claimed = rows.claim().await.unwrap().unwrap();
    assert!(rows.intend(&claimed, &GuildTold::Withdrawn).await.unwrap());
    let taken_back = row(&rows, &one).await;
    assert_eq!(taken_back.agent_ref, None);
    assert!(rows.listed(WORKSPACE).await.unwrap().is_empty());
    // What the workspace then says of that id is about no share here.
    rows.question(WORKSPACE, "agt_1").await.unwrap();
    assert!(!row(&rows, &one).await.questioned());
}

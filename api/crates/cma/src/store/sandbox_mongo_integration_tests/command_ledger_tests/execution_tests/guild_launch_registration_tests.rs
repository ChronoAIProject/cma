//! What a Guild workspace is told of a share, on a real replica set: listed
//! while a grant speaks for it, and taken back by the ending every grant
//! goes through, whatever ended it.
use super::*;
use crate::store::guild_registrations::COLLECTION as REGISTRATIONS;
use cma_trigger::guild_shares::work::{
    GuildDirectory, GuildListing, GuildListingAnswer, GuildRecognition, GuildRegistrar,
    GuildStanding, GuildWithdrawalAnswer, StoredTitles,
};
use std::sync::Mutex;

/// A workspaces' service that lists and takes back whatever it is asked,
/// and remembers what that was.
#[derive(Default)]
struct Told(Mutex<Vec<String>>);

impl Told {
    /// What it was asked since this was last read.
    fn heard(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

#[async_trait::async_trait]
impl GuildDirectory for Told {
    async fn list(&self, listing: &GuildListing) -> GuildListingAnswer {
        let (workspace, share) = (&listing.guild_workspace_id, &listing.share_id);
        let (owner, state) = (&listing.owner, listing.availability.as_str());
        let heard = format!("list {workspace} {share} of {owner} ({state})");
        self.0.lock().unwrap().push(heard);
        GuildListingAnswer::Listed {
            agent_ref: "agt_guild_1".into(),
        }
    }

    async fn standing(&self, _: &str, _: &str) -> GuildStanding {
        GuildStanding::Listed
    }

    async fn withdraw(
        &self,
        guild_workspace_id: &str,
        share: &GuildShareId,
    ) -> GuildWithdrawalAnswer {
        let heard = format!("withdraw {guild_workspace_id} {share}");
        self.0.lock().unwrap().push(heard);
        GuildWithdrawalAnswer::Withdrawn
    }

    async fn recognition(&self) -> GuildRecognition {
        GuildRecognition::Recognised
    }
}

impl Process {
    /// The rounds as a process that has just started runs them. It knows
    /// nothing of earlier rounds, so the notices are due at once.
    fn registrar(&self, directory: &Arc<Told>) -> GuildRegistrar {
        let ending = Arc::new(self.store.guild_launch_ending());
        GuildRegistrar::new(
            Arc::new(self.store.guild_shares()),
            Arc::new(self.store.guild_launch_grants()),
            ending.clone(),
            ending,
            Arc::new(StoredTitles(self.store.clone())),
            Arc::new(self.store.guild_registrations()),
            directory.clone(),
            self.policy,
        )
    }
}

impl World {
    async fn told(&self) -> Option<Document> {
        let rows = self.database.collection::<Document>(REGISTRATIONS);
        let id = self.share.share_id.as_str();
        rows.find_one(doc! {"_id": id}).await.unwrap()
    }

    /// The share told as taking work.
    fn listed(&self) -> String {
        self.told_as("active")
    }

    /// The share told as listed and taking no work.
    fn paused(&self) -> String {
        self.told_as("paused")
    }

    fn told_as(&self, state: &str) -> String {
        let (share, owner) = (&self.share.share_id, &self.agent.owner);
        format!("list {WORKSPACE} {share} of {owner} ({state})")
    }

    fn withdrawn(&self) -> String {
        format!("withdraw {WORKSPACE} {}", self.share.share_id)
    }
}

/// The rounds as a deployment puts them together, against a server in
/// Guild's place: what Guild is sent is read off the request itself.
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn the_name_a_workspace_is_sent_has_what_looks_like_a_credential_taken_out() {
    use layer2_core::sandbox::{AgentTitle, AgentTitleStore as _};
    let (world, _) = owned("guild_registration_name").await;
    crate::store::prepare_guild_registrations_for_test(&world.database).await;
    // The owner named the Agent, and the name holds something shaped
    // like a credential of this service's own and something the scanner
    // finds. Neither stands in this file as it is written there.
    let own = format!("nyxid_{}", "0123456789abcdef".repeat(2));
    let title = AgentTitle::new(format!("Builds {own} other-kind")).unwrap();
    let store = &world.process.store;
    let named = store.set_user_agent_title(&world.agent.id, &title, at(0));
    named.await.unwrap();

    let guild = crate::guild::ListingGuild::new().await;
    let scanner = crate::guild::TestScanner::new(
        "input=$(/bin/cat)\n\
         case \"$input\" in *other-kind*) printf '[{\"Secret\":\"other-kind\"}]'; exit 42;; esac\n\
         printf '[]'",
    );
    let screen = Arc::new(scanner.screen());
    let policy = world.process.policy;
    let rounds =
        crate::composition::guild_registration_rounds(store, guild.client(), screen, policy);
    let round = rounds.round().await;
    assert_eq!(round.listed, 1, "{round:?}");

    let listings = guild.listings();
    assert_eq!(listings.len(), 1);
    assert_eq!(listings[0]["name"], "Builds [REDACTED] [REDACTED]");
    let sent = listings[0].to_string();
    assert!(!sent.contains("0123456789abcdef") && !sent.contains("other-kind"));
    assert_eq!(listings[0]["state"], "active");
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_share_whose_owner_was_disabled_is_taken_back_by_the_ordinary_ending() {
    let (world, heard) = owned("guild_registration_disabled").await;
    crate::store::prepare_guild_registrations_for_test(&world.database).await;
    let guild = Arc::new(Told::default());
    let replica = world.restarted(world.policy).await;
    let round = |process: &Process| process.registrar(&guild);

    // The grant is on record. Two replicas find it at once and the
    // workspace is told once: the share is listed for its owner, and
    // takes work.
    let (one, two) = (round(&world.process), round(&replica));
    let (first, second) = tokio::join!(one.round(), two.round());
    assert_eq!(first.listed + second.listed, 1, "{first:?} {second:?}");
    assert_eq!(first.attended + second.attended, 1);
    assert_eq!(guild.heard(), [world.listed()]);
    let told = world.told().await.unwrap();
    assert_eq!(told.get_str("told").ok(), Some("listed"));
    assert_eq!(told.get_str("availability").ok(), Some("active"));
    assert_eq!(told.get_str("agent_ref").ok(), Some("agt_guild_1"));
    assert_eq!(told.get_bool("confirmed").ok(), Some(true));
    assert_eq!(told.get_str("guild_workspace_id").ok(), Some(WORKSPACE));
    // The record names nobody and holds nothing the owner wrote.
    let mut fields: Vec<_> = told.keys().map(String::as_str).collect();
    fields.sort_unstable();
    let expected = [
        "_id",
        "agent_ref",
        "attempts",
        "availability",
        "claim",
        "confirmed",
        "confirmed_at",
        "document_schema_version",
        "due_at",
        "guild_workspace_id",
        "heeded",
        "lease_until",
        "sweep_due",
        "told",
    ];
    assert_eq!(fields, expected);
    // Told once, nothing is told again while nothing changes.
    for process in [&world.process, &replica] {
        assert_eq!(round(process).round().await.attended, 0);
    }
    assert!(guild.heard().is_empty());

    // A run is under way when the identity source says the owner was
    // disabled. The grant is ended as any grant is.
    let (_, command, turn) = world.run("run-1").await;
    world.disabled("notice-1", 2).await;
    assert_eq!(world.process.owners().round().await.ended, 1);
    assert_eq!(world.ended().await, stopping("revoked"));
    let ending = world.process.ending();
    ending.round().await;
    let stops = world.stops().await;
    assert_eq!(stops.len(), 1, "{stops:?}");
    assert_eq!(stops[0].target_turn, Some(turn));
    assert_eq!(world.todos().await.len(), 1);

    // The turn has been asked to stop and has not stopped. The notice is
    // there. The share stays listed, and the workspace is told once that
    // it takes no work meanwhile.
    let mut paused = 0;
    for process in [&world.process, &replica] {
        let met = round(process).round().await;
        assert_eq!((met.withdrawn, met.discharged), (0, 0));
        paused += met.listed;
    }
    assert_eq!(paused, 1);
    assert_eq!(guild.heard(), [world.paused()]);
    let told = world.told().await.unwrap();
    assert_eq!(told.get_str("told").ok(), Some("listed"));
    assert_eq!(told.get_str("availability").ok(), Some("paused"));

    // The turn ends and the ending completes. Only now is the share taken
    // back, once, by its two ids, with no path of its own for a disabled
    // owner.
    replica.work("replica-two", &stops[0]).await;
    world.turn_ends(&command, TurnStopReason::Cancelled).await;
    ending.round().await;
    assert_eq!(world.ended().await, done("revoked"));
    let (one, two) = (round(&world.process), round(&replica));
    let (first, second) = tokio::join!(one.round(), two.round());
    let withdrawn = first.withdrawn + second.withdrawn;
    assert_eq!(withdrawn, 1, "{first:?} {second:?}");
    assert_eq!(guild.heard(), [world.withdrawn()]);
    assert_eq!(world.told().await, None);
    // The notice goes once the share is found no longer listed, by
    // whichever replica finds it so first.
    let later = round(&replica).round().await;
    let discharged = first.discharged + second.discharged + later.discharged;
    assert_eq!(discharged, 1, "{first:?} {second:?} {later:?}");
    assert!(world.todos().await.is_empty());
    for process in [&world.process, &replica] {
        assert_eq!(round(process).round().await, Default::default());
    }
    assert!(guild.heard().is_empty());
    assert_eq!(heard.all(), ["prompt", "cancel"]);
    world.discard().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_share_never_listed_leaves_nothing_to_take_back() {
    let (world, _heard) = owned("guild_registration_untold").await;
    crate::store::prepare_guild_registrations_for_test(&world.database).await;
    let guild = Arc::new(Told::default());

    // The owner takes the grant back before any round saw it. Its ending
    // leaves a notice, as every ending does.
    world.revoke().await;
    world.process.ending().round().await;
    assert_eq!(world.ended().await, done("revoked"));
    assert_eq!(world.todos().await.len(), 1);

    // Nothing was ever told of the share, so nothing is said now and the
    // notice is done with.
    let met = world.process.registrar(&guild).round().await;
    assert_eq!((met.enrolled, met.attended, met.discharged), (0, 0, 1));
    assert!(guild.heard().is_empty());
    assert!(world.todos().await.is_empty());
    assert_eq!(world.told().await, None);
    world.discard().await;
}

#[path = "guild_launch_run_tests.rs"]
mod runs;

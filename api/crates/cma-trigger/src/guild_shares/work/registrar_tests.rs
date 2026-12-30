use super::*;
use crate::guild_shares::{
    launch::{
        GuildLaunchAccess, GuildLaunchEndReason, GuildLaunchGrantId, GuildLaunchGrantState,
        InMemoryGuildLaunchEndingStore, InMemoryGuildLaunchGrantStore, InMemoryGuildLaunchUseStore,
    },
    work::{
        GuildAvailability, GuildListing, GuildListingAnswer, GuildListingRefusal,
        GuildRegistration, GuildRegistrationStep, GuildRegistrationStore, GuildStanding,
        GuildWithdrawalAnswer, InMemoryGuildRegistrationStore, CLAIM_SECONDS, REFRESH_SECONDS,
    },
    GuildShare, GuildShareState, InMemoryGuildShareStore,
};
use layer2_core::{AgentId, SubjectId};
use std::{collections::BTreeMap, num::NonZeroU32};

#[path = "registrar_standing_tests.rs"]
mod standing;
#[path = "registrar_values_tests.rs"]
mod values;

const NOW: &str = "2026-12-25T10:00:00Z";
const WORKSPACE: &str = "gws_alpha";
const OWNER: &str = "owner-a";
const AGENT: &str = "agt_a";
const GUILD_AGENT: &str = "agt_guild_1";
/// Starts a grant allows in a day.
const DAILY: u32 = 5;

/// A workspaces' service that answers as it is told to and remembers what
/// it was asked. Unless told otherwise it lists, takes back, has every
/// share it is asked about on its list, and knows this service.
#[derive(Default)]
struct Directory {
    heard: Mutex<Vec<String>>,
    listing: Mutex<Option<GuildListingAnswer>>,
    withdrawal: Mutex<Option<GuildWithdrawalAnswer>>,
    recognition: Mutex<Option<GuildRecognition>>,
    standing: Mutex<Option<GuildStanding>>,
    asked: Mutex<Vec<String>>,
    /// It is from before work asked for values, and lists nothing it is
    /// told hands them in.
    knows_no_values: Mutex<bool>,
}

impl Directory {
    fn lists(&self, answer: GuildListingAnswer) {
        *self.listing.lock().unwrap() = Some(answer);
    }

    fn withdraws(&self, answer: GuildWithdrawalAnswer) {
        *self.withdrawal.lock().unwrap() = Some(answer);
    }

    fn recognises(&self, answer: GuildRecognition) {
        *self.recognition.lock().unwrap() = Some(answer);
    }

    fn stands(&self, answer: GuildStanding) {
        *self.standing.lock().unwrap() = Some(answer);
    }

    /// What it was asked to list or take back since this was last read.
    fn heard(&self) -> Vec<String> {
        std::mem::take(&mut *self.heard.lock().unwrap())
    }

    /// The Agents it was asked about since this was last read. Asking
    /// changes nothing there.
    fn asked(&self) -> Vec<String> {
        std::mem::take(&mut *self.asked.lock().unwrap())
    }
}

#[async_trait::async_trait]
impl GuildDirectory for Directory {
    async fn list(&self, listing: &GuildListing) -> GuildListingAnswer {
        tokio::task::yield_now().await;
        let valued = match listing.values {
            true => " handing in values",
            false => "",
        };
        self.heard.lock().unwrap().push(format!(
            "list {} {} of {} as {} ({}){valued}",
            listing.guild_workspace_id,
            listing.share_id,
            listing.owner,
            listing.name,
            listing.availability.as_str(),
        ));
        if listing.values && *self.knows_no_values.lock().unwrap() {
            return GuildListingAnswer::NoValues;
        }
        let told = self.listing.lock().unwrap().clone();
        told.unwrap_or(GuildListingAnswer::Listed {
            agent_ref: GUILD_AGENT.into(),
        })
    }

    async fn standing(&self, guild_workspace_id: &str, agent_ref: &str) -> GuildStanding {
        let asked = format!("{guild_workspace_id} {agent_ref}");
        self.asked.lock().unwrap().push(asked);
        let told = *self.standing.lock().unwrap();
        told.unwrap_or(GuildStanding::Listed)
    }

    async fn withdraw(
        &self,
        guild_workspace_id: &str,
        share: &GuildShareId,
    ) -> GuildWithdrawalAnswer {
        tokio::task::yield_now().await;
        let asked = format!("withdraw {guild_workspace_id} {share}");
        self.heard.lock().unwrap().push(asked);
        let told = *self.withdrawal.lock().unwrap();
        told.unwrap_or(GuildWithdrawalAnswer::Withdrawn)
    }

    async fn recognition(&self) -> GuildRecognition {
        let told = *self.recognition.lock().unwrap();
        told.unwrap_or(GuildRecognition::Recognised)
    }
}

#[derive(Default)]
struct Names {
    given: Mutex<BTreeMap<String, String>>,
    unreadable: Mutex<bool>,
}

#[async_trait::async_trait]
impl GuildListingNames for Names {
    async fn owner_given(&self, agent: &AgentId) -> Result<Option<String>, GuildShareError> {
        if *self.unreadable.lock().unwrap() {
            return Err(GuildShareError::Unavailable);
        }
        Ok(self.given.lock().unwrap().get(agent.as_str()).cloned())
    }
}

/// One owner's Agent shared with one workspace, and everything the rounds
/// read and write.
struct World {
    shares: Arc<InMemoryGuildShareStore>,
    grants: Arc<InMemoryGuildLaunchGrantStore>,
    ending: Arc<InMemoryGuildLaunchEndingStore>,
    rows: Arc<InMemoryGuildRegistrationStore>,
    names: Arc<Names>,
    directory: Arc<Directory>,
    share: GuildShare,
}

fn share(id: &str, agent: &str) -> GuildShare {
    GuildShare {
        share_id: GuildShareId(id.into()),
        owner: SubjectId::new(OWNER),
        guild_workspace_id: WORKSPACE.into(),
        current_agent_id: AgentId(agent.into()),
        agent_lineage: vec![AgentId(agent.into())],
        state: GuildShareState::Active,
        mapping_version: 1,
        created_at: NOW.into(),
        updated_at: NOW.into(),
    }
}

impl World {
    async fn new() -> Self {
        let grants = Arc::new(InMemoryGuildLaunchGrantStore::default());
        grants.set_now(NOW);
        let uses = Arc::new(InMemoryGuildLaunchUseStore::default());
        let world = Self {
            shares: Arc::default(),
            ending: Arc::new(InMemoryGuildLaunchEndingStore::over(grants.clone(), uses)),
            grants,
            rows: Arc::default(),
            names: Arc::default(),
            directory: Arc::default(),
            share: share("gsh_0123456789abcdef0123456789abcdef", AGENT),
        };
        world.shares.insert(&world.share).await.unwrap();
        world
    }

    /// The rounds as one replica runs them, with launches on.
    fn registrar(&self) -> GuildRegistrar {
        self.registrar_under(GuildLaunchPolicy {
            enabled: true,
            daily_limit: NonZeroU32::new(DAILY),
            total_limit: NonZeroU32::new(20),
        })
    }

    fn registrar_under(&self, policy: GuildLaunchPolicy) -> GuildRegistrar {
        GuildRegistrar::new(
            self.shares.clone(),
            self.grants.clone(),
            self.ending.clone(),
            self.ending.clone(),
            self.names.clone(),
            self.rows.clone(),
            self.directory.clone(),
            policy,
        )
    }

    /// The owner lets the workspace start `share`.
    async fn granted(&self, share: &GuildShare, key: &str) -> GuildLaunchGrant {
        let grant = Self::grant(share, key);
        self.grants.insert(&grant).await.unwrap();
        grant
    }

    /// A grant of `share` as it is first given.
    fn grant(share: &GuildShare, key: &str) -> GuildLaunchGrant {
        GuildLaunchGrant {
            grant_id: GuildLaunchGrantId::generate(),
            owner: share.owner.clone(),
            guild_workspace_id: share.guild_workspace_id.clone(),
            share_id: share.share_id.clone(),
            agent_id: share.current_agent_id.clone(),
            mapping_version: share.mapping_version,
            access: GuildLaunchAccess::Owner,
            state: GuildLaunchGrantState::Active,
            end: None,
            granted_at: NOW.into(),
            expires_at: "2026-12-30T10:00:00Z".into(),
            used_total: 0,
            usage_day: NOW[..10].into(),
            used_today: 0,
            admission_fence: 0,
            key_sha256: layer2_core::document_artifacts::digest(key.as_bytes()),
            owner_last_disabled_ms: None,
        }
    }

    /// Why the grant ended, as it is stored.
    async fn end_of(&self, grant: &GuildLaunchGrant) -> Option<GuildLaunchEndReason> {
        let stored = self.grants.get(&grant.grant_id).await.unwrap().unwrap();
        stored.end.map(|end| end.reason)
    }

    /// The grant ends and its work is asked to stop, which leaves the
    /// notice that the share is to be taken back.
    async fn ended(&self, grant: &GuildLaunchGrant, reason: GuildLaunchEndReason) {
        let ended = self.grants.end(&grant.grant_id, reason).await.unwrap();
        let notice = GuildArchiveTodo::owed(&ended.unwrap(), NOW).unwrap();
        self.ending.owe(&notice).await.unwrap();
    }

    /// The ended grant's work has stopped.
    async fn stopped(&self, grant: &GuildLaunchGrant) {
        self.ending.finish(&grant.grant_id).await.unwrap();
    }

    /// Time passes on the records' clock and on this replica's.
    async fn pass(&self, seconds: u64) {
        self.rows.advance(seconds);
        tokio::time::advance(Duration::from_secs(seconds)).await;
    }

    fn row(&self) -> Option<GuildRegistration> {
        self.rows
            .rows()
            .into_iter()
            .find(|row| row.share_id == self.share.share_id)
    }

    /// The share told as taking work.
    fn listed(&self, name: &str) -> String {
        self.told(name, "active")
    }

    /// The share told as listed and taking no work.
    fn paused(&self, name: &str) -> String {
        self.told(name, "paused")
    }

    fn told(&self, name: &str, availability: &str) -> String {
        let share = &self.share;
        format!(
            "list {WORKSPACE} {} of {OWNER} as {name} ({availability})",
            share.share_id
        )
    }

    fn asked(&self) -> String {
        format!("{WORKSPACE} {GUILD_AGENT}")
    }

    fn withdrawn(&self) -> String {
        format!("withdraw {WORKSPACE} {}", self.share.share_id)
    }
}

const UNNAMED: &str = "CMA Agent abcdef";

#[tokio::test(start_paused = true)]
async fn a_share_is_listed_while_a_grant_speaks_for_it() {
    let world = World::new().await;
    let rounds = world.registrar();

    // A share nobody has let the workspace start is not told of.
    let round = rounds.round().await;
    assert_eq!(round, GuildRegistrationRound::default());
    assert!(world.directory.heard().is_empty() && world.rows.rows().is_empty());

    // The grant is recorded first. The round that finds it lists the share
    // for its owner under a name that says nothing of the Agent.
    world.granted(&world.share, "grant-1").await;
    let round = rounds.round().await;
    assert_eq!((round.enrolled, round.attended, round.listed), (1, 1, 1));
    assert_eq!(world.directory.heard(), [world.listed(UNNAMED)]);
    let row = world.row().unwrap();
    assert_eq!(row.agent_ref.as_deref(), Some(GUILD_AGENT));
    assert!(row.confirmed && row.attempts == 0 && row.refusal.is_none());
    assert!(matches!(row.told, Some(GuildTold::Listed { .. })));
    assert_eq!(row.guild_workspace_id, WORKSPACE);

    // Until a day has passed nothing is told again, however many rounds.
    for _ in 0..3 {
        world.pass(3600).await;
        let round = rounds.round().await;
        assert_eq!((round.enrolled, round.attended, round.deferred), (0, 0, 0));
    }
    assert!(world.directory.heard().is_empty());

    // After a day it is, with the name its owner has chosen since.
    let named = (AGENT.to_owned(), "Release notes".to_owned());
    world.names.given.lock().unwrap().extend([named]);
    world.pass(REFRESH_SECONDS).await;
    assert_eq!(rounds.round().await.listed, 1);
    assert_eq!(world.directory.heard(), [world.listed("Release notes")]);
    // And again a day later with nothing changed.
    world.pass(REFRESH_SECONDS - 1).await;
    assert_eq!(rounds.round().await.attended, 0);
    world.pass(1).await;
    assert_eq!(rounds.round().await.listed, 1);
    assert_eq!(world.directory.heard(), [world.listed("Release notes")]);
}

#[tokio::test(start_paused = true)]
async fn a_share_is_taken_back_only_once_its_grant_has_ended_and_its_work_has_stopped() {
    let world = World::new().await;
    let rounds = world.registrar();
    let grant = world.granted(&world.share, "grant-1").await;
    rounds.round().await;
    world.directory.heard();

    // The owner takes the grant back. Its work is asked to stop, which is
    // not its work having stopped: the notice waits. The share stays
    // listed meanwhile, and is told once as taking no work.
    world.ended(&grant, GuildLaunchEndReason::Revoked).await;
    for _ in 0..3 {
        world.pass(30).await;
        let round = rounds.round().await;
        assert_eq!((round.discharged, round.withdrawn), (0, 0));
    }
    assert_eq!(world.directory.heard(), [world.paused(UNNAMED)]);
    assert_eq!(world.ending.todos().len(), 1);
    assert!(world.row().unwrap().confirmed);

    // Once it has stopped, the next look at the notices has the share
    // taken back, by its two ids alone.
    world.stopped(&grant).await;
    world.pass(30).await;
    let round = rounds.round().await;
    assert_eq!((round.attended, round.withdrawn), (1, 1));
    assert_eq!(world.directory.heard(), [world.withdrawn()]);
    assert_eq!(world.row(), None);
    // The notice goes when the share is found no longer listed.
    assert_eq!(world.ending.todos().len(), 1);
    world.pass(30).await;
    assert_eq!(rounds.round().await.discharged, 1);
    assert!(world.ending.todos().is_empty() && world.directory.heard().is_empty());

    // Given again, the share is listed again under the same id.
    world.granted(&world.share, "grant-2").await;
    assert_eq!(rounds.round().await.listed, 1);
    assert_eq!(world.directory.heard(), [world.listed(UNNAMED)]);
}

#[tokio::test(start_paused = true)]
async fn a_share_the_workspace_was_never_told_of_is_not_taken_back() {
    let world = World::new().await;
    let rounds = world.registrar();

    // Given and taken back before any round saw it.
    let grant = world.granted(&world.share, "grant-1").await;
    world.ended(&grant, GuildLaunchEndReason::Revoked).await;
    world.stopped(&grant).await;
    assert_eq!(rounds.round().await.discharged, 1);
    assert!(world.ending.todos().is_empty() && world.rows.rows().is_empty());

    // Given while the workspaces' service did not know this one, so that
    // its record was made and nothing was told, and then taken back.
    world.directory.recognises(GuildRecognition::Unrecognised);
    world.pass(300).await;
    let grant = world.granted(&world.share, "grant-2").await;
    let round = rounds.round().await;
    assert_eq!((round.enrolled, round.attended), (1, 0));
    assert!(round.unrecognised);
    assert_eq!(world.row().unwrap().told, None);
    world.ended(&grant, GuildLaunchEndReason::Revoked).await;
    world.stopped(&grant).await;
    world.directory.recognises(GuildRecognition::Recognised);
    world.pass(30).await;
    let round = rounds.round().await;
    assert_eq!((round.attended, round.withdrawn), (1, 0));
    assert_eq!(world.row(), None);
    world.pass(30).await;
    assert_eq!(rounds.round().await.discharged, 1);
    assert!(world.directory.heard().is_empty());
}

#[tokio::test(start_paused = true)]
async fn what_was_about_to_be_told_is_taken_back_even_without_an_answer_on_record() {
    let world = World::new().await;
    let rounds = world.registrar();

    // A replica recorded that it was about to list the share and was lost
    // before any answer was recorded.
    let share_id = &world.share.share_id;
    world.rows.enroll(share_id, WORKSPACE).await.unwrap();
    let claimed = world.rows.claim().await.unwrap().unwrap();
    let told = GuildTold::Listed {
        availability: GuildAvailability::Paused,
    };
    assert!(world.rows.intend(&claimed, &told).await.unwrap());

    // Its claim keeps others away for a while.
    assert_eq!(rounds.round().await.attended, 0);
    world.pass(CLAIM_SECONDS).await;
    // No grant speaks for the share, and it may have been listed.
    let round = rounds.round().await;
    assert_eq!((round.attended, round.withdrawn), (1, 1));
    assert_eq!(world.directory.heard(), [world.withdrawn()]);
    assert_eq!(world.row(), None);
    // The replica that was lost writes nothing once its claim is gone.
    let step = GuildRegistrationStep::Confirmed {
        agent_ref: GUILD_AGENT.into(),
        look_again: None,
    };
    assert!(!world.rows.settle(&claimed, &step).await.unwrap());
}

#[tokio::test(start_paused = true)]
async fn a_later_grant_takes_the_place_of_an_earlier_notice() {
    let world = World::new().await;
    let rounds = world.registrar();
    let first = world.granted(&world.share, "grant-1").await;
    rounds.round().await;
    world.directory.heard();

    // The first grant ends for good and the owner gives another before the
    // notices are next looked at.
    world.ended(&first, GuildLaunchEndReason::Revoked).await;
    world.stopped(&first).await;
    let second = world.granted(&world.share, "grant-2").await;
    world.pass(30).await;
    let round = rounds.round().await;
    assert_eq!(
        (round.discharged, round.withdrawn, round.attended),
        (1, 0, 0)
    );
    assert!(world.ending.todos().is_empty() && world.directory.heard().is_empty());
    assert!(world.row().unwrap().confirmed);

    // While the second grant's work may not have stopped, an earlier
    // notice takes nothing back either. The share takes no work.
    world.ended(&second, GuildLaunchEndReason::Revoked).await;
    world.pass(30).await;
    assert_eq!(rounds.round().await.withdrawn, 0);
    assert_eq!(world.directory.heard(), [world.paused(UNNAMED)]);
    world.stopped(&second).await;
    world.pass(30).await;
    assert_eq!(rounds.round().await.withdrawn, 1);
    assert_eq!(world.directory.heard(), [world.withdrawn()]);
}

#[tokio::test(start_paused = true)]
async fn a_share_whose_records_are_gone_is_taken_back_by_its_ids_alone() {
    let world = World::new().await;
    let rounds = world.registrar();
    let grant = world.granted(&world.share, "grant-1").await;
    rounds.round().await;
    world.directory.heard();

    // The owner's account is erased: the share is gone while the grant
    // still reads active. Nothing is told until the grant has ended and
    // its work has stopped.
    world.shares.erase(&world.share.share_id);
    world.pass(REFRESH_SECONDS).await;
    let round = rounds.round().await;
    assert_eq!((round.attended, round.listed, round.withdrawn), (1, 0, 0));
    assert!(world.directory.heard().is_empty());
    assert_eq!(world.rows.due_in(&world.share.share_id), Some(30));

    world
        .ended(&grant, GuildLaunchEndReason::ShareChanged)
        .await;
    world.pass(30).await;
    assert_eq!(rounds.round().await.withdrawn, 0);
    world.stopped(&grant).await;
    world.pass(30).await;
    assert_eq!(rounds.round().await.withdrawn, 1);
    assert_eq!(world.directory.heard(), [world.withdrawn()]);
    assert_eq!(world.row(), None);
}

#[tokio::test(start_paused = true)]
async fn a_grant_that_no_longer_speaks_for_its_share_lists_nothing() {
    let world = World::new().await;
    let rounds = world.registrar();
    world.granted(&world.share, "grant-1").await;
    // The owner cancels the share before any round. The grant still reads
    // active until the rounds that end grants have seen it.
    let cancelled = GuildShare {
        state: GuildShareState::Cancelled,
        ..world.share.clone()
    };
    world.shares.replace(1, &cancelled).await.unwrap();
    let round = rounds.round().await;
    assert_eq!((round.enrolled, round.attended, round.listed), (1, 1, 0));
    assert!(world.directory.heard().is_empty());
    assert_eq!(world.row().unwrap().told, None);
    assert_eq!(world.rows.due_in(&world.share.share_id), Some(30));
}

#[tokio::test(start_paused = true)]
async fn a_workspace_that_refuses_is_asked_again_once_someone_could_have_changed_something() {
    let world = World::new().await;
    let rounds = world.registrar();
    world.granted(&world.share, "grant-1").await;
    let share_id = &world.share.share_id;

    for (refusal, wait) in [
        (GuildListingRefusal::WorkspaceStopped, 600),
        (GuildListingRefusal::WorkspaceFull, 600),
        (GuildListingRefusal::OwnerNotMember, 600),
        (GuildListingRefusal::NotConnected, 600),
        (GuildListingRefusal::NotPermitted, 600),
        (GuildListingRefusal::Other, 3600),
    ] {
        world.directory.lists(GuildListingAnswer::Refused(refusal));
        let round = rounds.round().await;
        assert_eq!((round.attended, round.listed, round.deferred), (1, 0, 1));
        // Only ever asked to list: a refusal takes nothing back.
        assert_eq!(world.directory.heard(), [world.listed(UNNAMED)]);
        let row = world.row().unwrap();
        assert_eq!(row.refusal, Some(refusal));
        assert!(!row.confirmed && row.agent_ref.is_none());
        assert_eq!(world.rows.due_in(share_id), Some(wait));
        // Not a moment sooner.
        world.pass(wait - 1).await;
        assert_eq!(rounds.round().await.attended, 0);
        world.pass(1).await;
    }

    // Once the workspace lists it, nothing is left of the refusals.
    world.directory.lists(GuildListingAnswer::Listed {
        agent_ref: GUILD_AGENT.into(),
    });
    assert_eq!(rounds.round().await.listed, 1);
    let row = world.row().unwrap();
    assert!(row.confirmed && row.refusal.is_none() && row.attempts == 0);
}

#[tokio::test(start_paused = true)]
async fn an_unanswered_attempt_waits_longer_each_time_and_ends_the_round() {
    let world = World::new().await;
    let rounds = world.registrar();
    let other = share("gsh_fedcba9876543210fedcba9876543210", "agt_b");
    world.shares.insert(&other).await.unwrap();
    world.granted(&world.share, "grant-1").await;
    world.granted(&other, "grant-2").await;
    world.directory.lists(GuildListingAnswer::Later(None));

    // The first that goes unanswered ends the round: the other share is
    // not tried against a service that is not answering.
    let round = rounds.round().await;
    assert_eq!((round.enrolled, round.attended, round.deferred), (2, 1, 1));
    assert_eq!(world.directory.heard().len(), 1);
    let waits = |world: &World| {
        let first = world.rows.due_in(&world.share.share_id).unwrap();
        (first, world.rows.due_in(&other.share_id).unwrap())
    };
    assert_eq!(waits(&world), (5, 0));
    // The other takes its turn in the next round.
    assert_eq!(rounds.round().await.attended, 1);
    assert_eq!(waits(&world), (5, 5));
    world.directory.heard();

    // Five seconds, then twice as long each time, and never over an hour.
    let solo = World::new().await;
    let rounds = solo.registrar();
    let share_id = &solo.share.share_id;
    solo.granted(&solo.share, "grant-1").await;
    solo.directory.lists(GuildListingAnswer::Later(None));
    rounds.round().await;
    let mut waited = vec![solo.rows.due_in(share_id).unwrap()];
    for _ in 0..11 {
        solo.pass(solo.rows.due_in(share_id).unwrap()).await;
        rounds.round().await;
        waited.push(solo.rows.due_in(share_id).unwrap());
    }
    let expected = [5, 10, 20, 40, 80, 160, 320, 640, 1280, 2560, 3600, 3600];
    assert_eq!(waited, expected);
    let row = solo.row().unwrap();
    assert_eq!(
        (row.refusal, row.attempts, row.confirmed),
        (None, 12, false)
    );
    // Only ever asked to list, once each time.
    assert_eq!(solo.directory.heard(), vec![solo.listed(UNNAMED); 12]);

    // What the service asks for is waited out, up to the same hour.
    let asked = Some(Duration::from_secs(7200));
    solo.directory.lists(GuildListingAnswer::Later(asked));
    solo.pass(3600).await;
    rounds.round().await;
    assert_eq!(solo.rows.due_in(share_id), Some(3600));
    let fresh = World::new().await;
    fresh.granted(&fresh.share, "grant-1").await;
    let asked = Some(Duration::from_secs(90));
    fresh.directory.lists(GuildListingAnswer::Later(asked));
    fresh.registrar().round().await;
    assert_eq!(fresh.rows.due_in(&fresh.share.share_id), Some(90));
}

#[tokio::test(start_paused = true)]
async fn a_workspace_that_is_gone_counts_as_taken_back_only_while_this_service_is_known() {
    let world = World::new().await;
    let rounds = world.registrar();
    let grant = world.granted(&world.share, "grant-1").await;
    rounds.round().await;
    world.ended(&grant, GuildLaunchEndReason::Revoked).await;
    world.stopped(&grant).await;
    world.directory.heard();
    let share_id = &world.share.share_id;

    // The workspace reads as gone, and asked afterwards the service does
    // not know this one: under a wrong identity every workspace reads so.
    // The share stays to be taken back.
    world
        .directory
        .withdraws(GuildWithdrawalAnswer::NotConnected);
    world.directory.recognises(GuildRecognition::Unrecognised);
    world.pass(30).await;
    let round = rounds.round().await;
    assert_eq!((round.attended, round.withdrawn, round.deferred), (1, 0, 1));
    assert_eq!(world.directory.heard(), [world.withdrawn()]);
    let row = world.row().unwrap();
    assert_eq!(
        (row.told, row.confirmed),
        (Some(GuildTold::Withdrawn), false)
    );
    assert_eq!(world.ending.todos().len(), 1);

    // While it is not known, no record is taken up at all.
    world.pass(30).await;
    let round = rounds.round().await;
    assert!(round.unrecognised && round.attended == 0);
    world.directory.recognises(GuildRecognition::Unknown);
    world.pass(30).await;
    assert!(rounds.round().await.unrecognised);
    assert!(world.directory.heard().is_empty());

    // Known again, the same answer means the share is not listed there.
    world.directory.recognises(GuildRecognition::Recognised);
    world.pass(30).await;
    let round = rounds.round().await;
    assert_eq!((round.attended, round.withdrawn), (1, 1));
    assert_eq!(world.directory.heard(), [world.withdrawn()]);
    assert_eq!(world.rows.due_in(share_id), None);
    world.pass(30).await;
    assert_eq!(rounds.round().await.discharged, 1);
}

#[tokio::test(start_paused = true)]
async fn a_share_that_cannot_be_taken_back_is_tried_until_its_time_is_up() {
    let world = World::new().await;
    let rounds = world.registrar();
    let grant = world.granted(&world.share, "grant-1").await;
    rounds.round().await;
    world.ended(&grant, GuildLaunchEndReason::Revoked).await;
    world.stopped(&grant).await;
    let share_id = &world.share.share_id;

    // The workspace no longer lets this service take anything back, or
    // refuses for a reason of its own. It is asked again, slowly.
    for (answer, refusal, wait) in [
        (
            GuildWithdrawalAnswer::NotPermitted,
            GuildListingRefusal::NotPermitted,
            600,
        ),
        (
            GuildWithdrawalAnswer::Refused,
            GuildListingRefusal::Other,
            3600,
        ),
    ] {
        world.directory.withdraws(answer);
        world.pass(3600).await;
        assert_eq!(rounds.round().await.withdrawn, 0);
        assert_eq!(world.row().unwrap().refusal, Some(refusal));
        assert_eq!(world.rows.due_in(share_id), Some(wait));
    }
    // Unanswered, it waits as a listing does.
    world
        .directory
        .withdraws(GuildWithdrawalAnswer::Later(None));
    world.pass(3600).await;
    rounds.round().await;
    assert_eq!(world.rows.due_in(share_id), Some(20));
    assert_eq!(world.row().unwrap().refusal, None);

    // It is given up on when the notice would be, thirty days after it
    // first set out to take the share back.
    world.pass(30 * 86_400 - 2 * 3600 - 1).await;
    assert!(world.row().is_some());
    world.pass(1).await;
    assert_eq!(world.row(), None);
}

#[tokio::test(start_paused = true)]
async fn two_replicas_tell_a_workspace_once() {
    let world = World::new().await;
    let (one, two) = (world.registrar(), world.registrar());
    world.granted(&world.share, "grant-1").await;
    let (first, second) = tokio::join!(one.round(), two.round());
    assert_eq!(first.listed + second.listed, 1);
    assert_eq!(first.attended + second.attended, 1);
    assert_eq!(world.directory.heard(), [world.listed(UNNAMED)]);
    assert_eq!(world.rows.rows().len(), 1);

    // And take it back once.
    let grant = world.grants.active(&world.share.share_id).await.unwrap();
    let grant = grant.unwrap();
    world.ended(&grant, GuildLaunchEndReason::Revoked).await;
    world.stopped(&grant).await;
    world.pass(30).await;
    let (first, second) = tokio::join!(one.round(), two.round());
    assert_eq!(first.withdrawn + second.withdrawn, 1);
    assert_eq!(world.directory.heard(), [world.withdrawn()]);
}

#[tokio::test(start_paused = true)]
async fn records_that_cannot_be_read_or_written_leave_everything_for_a_later_round() {
    let world = World::new().await;
    let rounds = world.registrar();
    world.granted(&world.share, "grant-1").await;

    world.rows.fail(true);
    let round = rounds.round().await;
    assert!(round.deferred >= 2 && round.listed == 0);
    assert!(world.directory.heard().is_empty());
    world.rows.fail(false);

    // A name that cannot be read is not a share without a name.
    *world.names.unreadable.lock().unwrap() = true;
    let round = rounds.round().await;
    assert_eq!((round.attended, round.listed, round.deferred), (1, 0, 1));
    assert!(world.directory.heard().is_empty());
    assert_eq!(world.row().unwrap().told, None);
    *world.names.unreadable.lock().unwrap() = false;

    // The claim of the round that failed runs out, and the share is listed.
    world.pass(CLAIM_SECONDS).await;
    assert_eq!(rounds.round().await.listed, 1);
    assert_eq!(world.directory.heard(), [world.listed(UNNAMED)]);
}

#[tokio::test(start_paused = true)]
async fn shares_this_version_cannot_read_do_not_keep_later_ones_from_being_listed() {
    let world = World::new().await;
    let rounds = world.registrar();
    // Three shares are given to the workspace, and what is recorded of
    // each is of a kind this version cannot read.
    let mut unread = Vec::new();
    for n in 0..3 {
        let other = share(&format!("gsh_{:032x}", n + 1), &format!("agt_unread_{n}"));
        world.shares.insert(&other).await.unwrap();
        world.granted(&other, &format!("grant-unread-{n}")).await;
        world.shares.spoil(&other.share_id, true);
        unread.push(other.share_id);
    }
    // Each is passed over in the round that takes it up, which goes on to
    // the next, and waits ten minutes.
    let round = rounds.round().await;
    assert_eq!((round.enrolled, round.attended), (3, 3));
    assert_eq!((round.unreadable, round.deferred, round.listed), (3, 0, 0));
    for share_id in &unread {
        assert_eq!(world.rows.due_in(share_id), Some(600));
    }

    // They are due again, and before the share that is given now. That
    // one is listed in the same round all the same.
    world.pass(601).await;
    world.granted(&world.share, "grant-1").await;
    let round = rounds.round().await;
    assert_eq!((round.enrolled, round.attended), (1, 4));
    assert_eq!((round.unreadable, round.deferred, round.listed), (3, 0, 1));
    assert_eq!(world.directory.heard(), [world.listed(UNNAMED)]);

    // A version that reads them lists them when they are next due.
    for share_id in &unread {
        world.shares.spoil(share_id, false);
    }
    world.pass(600).await;
    let round = rounds.round().await;
    assert_eq!((round.attended, round.unreadable, round.listed), (3, 0, 3));
    assert_eq!(world.directory.heard().len(), 3);
}

#[tokio::test(start_paused = true)]
async fn a_record_goes_by_its_time_though_no_round_takes_it_up() {
    const KEPT: u64 = 30 * 86_400;
    // The workspaces' service does not know this service, so no record is
    // taken up. One the workspace was never told of goes after thirty
    // days.
    let world = World::new().await;
    let rounds = world.registrar();
    world.directory.recognises(GuildRecognition::Unrecognised);
    world.granted(&world.share, "grant-1").await;
    let round = rounds.round().await;
    assert!(round.unrecognised && round.enrolled == 1 && round.attended == 0);
    assert_eq!(world.row().unwrap().told, None);
    world.pass(KEPT - 1).await;
    assert!(world.row().is_some());
    world.pass(1).await;
    assert_eq!(world.row(), None);

    // A listed share is kept while it is listed, however long.
    let world = World::new().await;
    let rounds = world.registrar();
    world.granted(&world.share, "grant-1").await;
    assert_eq!(rounds.round().await.listed, 1);
    world.directory.heard();
    world.directory.recognises(GuildRecognition::Unrecognised);
    world.pass(2 * KEPT).await;
    assert!(world.row().unwrap().confirmed);

    // Its owner's account is erased, and the share with it. No round
    // takes the record up, and it goes thirty days later.
    world.shares.erase(&world.share.share_id);
    world.rows.share_erased(&world.share.share_id);
    for _ in 0..2 {
        world.pass(3600).await;
        let round = rounds.round().await;
        assert!(round.unrecognised && round.attended == 0);
    }
    assert!(world.directory.heard().is_empty());
    world.pass(KEPT - 2 * 3600 - 1).await;
    assert!(world.row().is_some());
    world.pass(1).await;
    assert_eq!(world.row(), None);
}

#[tokio::test(start_paused = true)]
async fn a_share_erased_with_its_owners_account_is_not_listed_from_what_was_read_before() {
    let world = World::new().await;
    let rounds = world.registrar();
    let share_id = &world.share.share_id;
    let grant = world.granted(&world.share, "grant-1").await;
    world.directory.recognises(GuildRecognition::Unrecognised);
    assert_eq!(rounds.round().await.enrolled, 1);

    // The erasure of the share has marked its record. A round still
    // holds what it read of the share before: here the share and its
    // grant still read as they did.
    world.rows.share_erased(share_id);
    world.directory.recognises(GuildRecognition::Recognised);
    world.pass(30).await;
    let round = rounds.round().await;
    assert_eq!((round.attended, round.listed, round.deferred), (1, 0, 0));
    assert!(world.directory.heard().is_empty());
    assert_eq!(world.row().unwrap().told, None);

    // Read again once the share is gone and its grant has ended, there is
    // nothing to take back, and the record goes.
    world.shares.erase(share_id);
    world
        .ended(&grant, GuildLaunchEndReason::ShareChanged)
        .await;
    world.stopped(&grant).await;
    world.pass(CLAIM_SECONDS).await;
    let round = rounds.round().await;
    assert_eq!((round.attended, round.withdrawn), (1, 0));
    assert!(world.directory.heard().is_empty());
    assert_eq!(world.row(), None);
}

//! What this service holds for Guild stays in this service: followed here
//! from a signed event to the turn of the Agent it starts, with made-up
//! values in the place of everything held. None of them reaches what the
//! runtime is sent, the records of the Agent, or the request the Agent's
//! sandbox is started with.
use super::*;
use crate::guild::{signing_keys_in, GuildEventIntake, TestScanner, WorkingGuild};
use crate::store::guild_events::COLLECTION as EVENTS;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use layer2_core::signed_delivery::{DeliveryIntake as _, DeliveryOutcome, SignedDelivery};
use layer3_adapter::{hosted::HostedDeployment, ConversationInput};
use ring::hmac;
use serde_json::json;

const DELIVERY: &str = "dlv_01kd2yq6v8w3x5z7a9b1c2d3e4";
const TITLE: &str = "Nightly build of the release branch";
/// The number the workspace gives the work under. No other number in
/// this test is as long.
const FENCE: u64 = 7_310_552_917_446;

/// Everything this service holds for Guild, made up for this test and
/// put together here so that none of it stands in this file whole.
struct Held {
    /// Who this service asks for its token as, and what it proves that
    /// with.
    account: (String, String),
    /// What it is given in answer.
    granted: String,
    /// What Guild signs its events with.
    signing: String,
}

impl Held {
    fn new() -> Self {
        let run = |part: &str, times: usize| part.repeat(times);
        Self {
            account: (
                format!("guild-runtime-{}", run("c1d2", 4)),
                format!("made-up-proof-{}", run("9f8e", 8)),
            ),
            granted: format!("made-up-grant-{}", run("7a6b", 10)),
            signing: format!("whsec_{}", STANDARD.encode([0x5a_u8; 32])),
        }
    }

    /// Each value as it could turn up, with what it is for.
    fn values(&self) -> Vec<(&'static str, String)> {
        let signing = self.signing.trim_start_matches("whsec_").to_owned();
        vec![
            ("the account", self.account.0.clone()),
            ("the account's proof", self.account.1.clone()),
            ("what the account was given", self.granted.clone()),
            ("what events are signed with", signing),
            ("the number work is held under", FENCE.to_string()),
        ]
    }

    /// One event that offers `ITEM` to the listed Agent, as Guild sends
    /// it: signed now.
    fn offer(&self) -> (Vec<(String, String)>, Vec<u8>) {
        let event = json!({"specversion": "1.0", "id": "evt_offer_1",
            "type": "work_item.offered", "workspaceid": WORKSPACE,
            "sequence": "0000000000000000042",
            "data": {"work_item": {"id": ITEM}, "offer": 1,
                "candidates": [{"type": "agent", "id": GUILD_AGENT}]}});
        let body = json!([event]).to_string().into_bytes();
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            .to_string();
        let signer = signing_keys_in(&self.signing).unwrap().remove(0);
        let signer = hmac::Key::new(hmac::HMAC_SHA256, &signer);
        let message = [DELIVERY.as_bytes(), b".", at.as_bytes(), b".", &body].concat();
        let signed = format!("v1,{}", STANDARD.encode(hmac::sign(&signer, &message)));
        let headers = [
            ("webhook-id", DELIVERY.to_owned()),
            ("webhook-timestamp", at),
            ("webhook-signature", signed),
        ];
        let headers = headers.map(|(name, value)| (name.to_owned(), value));
        (headers.to_vec(), body)
    }
}

/// What Guild answers when it gives the work.
fn briefing() -> serde_json::Value {
    json!({
        "run": {"id": RUN, "work_item_id": ITEM, "fence": FENCE, "state": "active",
            "lease_expires_at": "2027-01-15T08:05:00Z"},
        "work_item": {"id": ITEM, "title": TITLE, "goal": "Say whether the build passes.",
            "acceptance_criteria": ["Each check is named."]},
    })
}

/// Everything the runtime was sent, as it was sent.
#[derive(Clone, Default)]
struct Sent(Arc<Mutex<Vec<String>>>);

impl Sent {
    fn sender(&self) -> ConversationInputSender {
        let sent = self.0.clone();
        ConversationInputSender::spawn(8, move |input: ConversationInput| {
            sent.lock().unwrap().push(format!("{input:?}"));
            async { Ok(()) }
        })
    }

    fn all(&self) -> String {
        self.0.lock().unwrap().join("\n")
    }
}

/// Every document of the database but those of `except`, as text.
async fn stored(database: &Database, except: &str) -> String {
    use futures_util::TryStreamExt;
    let mut text = String::new();
    for name in database.list_collection_names().await.unwrap() {
        if name == except {
            continue;
        }
        let rows = database.collection::<Document>(&name);
        let rows: Vec<Document> = rows
            .find(doc! {})
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap();
        for row in rows {
            text.push_str(&format!("{name}: {row}\n"));
        }
    }
    text
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn nothing_held_for_guild_reaches_the_agent_or_its_sandbox() {
    let held = Held::new();
    let sent = Sent::default();
    let policy = limits(5, 20);
    let world = World::heard("guild_held", policy, &[], Some(sent.sender())).await;
    crate::store::prepare_guild_registrations_for_test(&world.database).await;
    crate::store::prepare_guild_runs_for_test(&world.database).await;
    crate::store::prepare_guild_events_for_test(&world.database).await;
    let store = &world.process.store;

    // The rounds as a deployment puts them together, against a server in
    // the place of Guild and of the identity source: this service asks
    // for its token as the account, and calls Guild with what it is given.
    let account = (held.account.0.as_str(), held.account.1.as_str());
    let guild = WorkingGuild::giving(account, &held.granted, GUILD_AGENT, briefing()).await;
    let screen = Arc::new(TestScanner::new("printf '[]'").screen());
    let listing = crate::composition::guild_registration_rounds(
        store,
        guild.client(),
        screen.clone(),
        policy,
    );
    assert_eq!(listing.round().await.listed, 1);
    let (runner, intake) = crate::composition::guild_run_rounds(
        store,
        guild.client(),
        screen,
        world.process.launches.clone(),
        true,
    );

    // Guild says that there is work, signed with the secret it shares
    // with this service. The work is asked for, given, and put to the
    // Agent. The workspace is also asked what else it has open, which
    // is nothing.
    let (keys, runtime_id) = (held.signing.clone(), guild.runtime_id());
    let events = Arc::new(store.guild_work_events());
    let taking = GuildEventIntake::new(move || signing_keys_in(&keys), runtime_id, events);
    let (headers, body) = held.offer();
    let delivery = SignedDelivery {
        headers: &headers,
        body: &body,
    };
    assert_eq!(taking.deliver(delivery).await, DeliveryOutcome::Accepted);
    let found = intake.round().await;
    assert_eq!((found.attended, found.offered, found.swept), (1, 1, 1));
    let carried = runner.round().await;
    assert_eq!((carried.taken, carried.started), (1, 1));
    let record = world.uses().await.remove(0);
    assert!(record.use_key == RUN);
    let waiting = world.command(&record).await;
    world.process.work("replica-one", &waiting).await;
    assert_eq!(
        world.command(&record).await.status,
        AgentResponseStatus::InProgress
    );

    // What was looked through is what there is: the runtime was sent the
    // task, the records hold it, and the sandbox's request is the one a
    // runtime is started with.
    let parent = world.parent_now().await;
    let spec = crate::sandbox::sandbox_spec(&parent, "deployment-1").unwrap();
    let request = HostedDeployment::default().render(&spec).unwrap();
    let request = serde_json::to_string(&request).unwrap();
    let places = [
        ("what the runtime was sent", sent.all()),
        ("the records", stored(&world.database, RUNS).await),
        ("the sandbox's request", request),
    ];
    assert!(places[0].1.contains(TITLE) && places[1].1.contains(TITLE));
    assert!(places[1].1.contains(EVENTS) && places[1].1.contains("evt_offer_1"));
    assert!(places[2].1.contains("CHRONO_SANDBOX_ID") && !places[2].1.contains("GUILD"));
    for (place, text) in &places {
        for (what, value) in held.values() {
            assert!(!text.contains(&value), "{what} is in {place}");
        }
    }

    // Each of them was in use all the while: Guild was called with what
    // the account was given, the account proved itself to get it, and the
    // work is held under its number where this service keeps it.
    let heard = guild.heard();
    assert!(heard[0].contains("/oauth/token") && heard[0].contains(&held.account.1));
    let claim = heard.last().unwrap();
    assert!(claim.contains("/claim") && claim.contains(&held.granted));
    let run = world.held().await.unwrap();
    assert_eq!(run.get_i64("fence").ok(), i64::try_from(FENCE).ok());
    world.discard().await;
}

#[path = "guild_launch_mock_tests.rs"]
mod mock;

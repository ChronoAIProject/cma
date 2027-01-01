//! Same-epoch receiver renewal against MongoDB and the runtime gate port.
use super::tests::{active_parent, gate_effects, handle};
use super::*;
use crate::agent_manager::shard_router::DispatchRouting;
use crate::agent_manager::takeover::receiver_gate_port::{GateEvent, ReceiverGatePort};
use crate::store::{ActiveReceiverPurpose, MongoSandboxStore};
use layer2_core::agent_ownership::{
    ConfirmedMembership, Member, Membership, MembershipUpdate, PROTOCOL_VERSION,
};
use layer2_core::sandbox::store::SandboxStore;
use mongodb::{
    bson::{doc, Bson, Document},
    event::{command::CommandEvent, EventHandler},
    options::{ClientOptions, CollectionOptions, ReadConcern, WriteConcern},
    Client, Collection,
};
use std::sync::atomic::{AtomicUsize, Ordering};

const SLOW: Duration = Duration::from_millis(3_600);

fn member_routing(member: &str) -> DispatchRouting {
    let (router, routing) = DispatchRouting::standalone(member.into());
    let now = Instant::now();
    router
        .replace_membership(
            &MembershipUpdate::Confirmed(ConfirmedMembership {
                sequence: 1,
                routing_generation: 1,
                membership: Membership {
                    now_ms: 0,
                    members: vec![Member {
                        instance_id: member.into(),
                        protocol: PROTOCOL_VERSION,
                        relay_address: "http://manager.invalid".into(),
                        expires_at_ms: 600_000,
                        draining: false,
                        owned_agents: 0,
                        max_owned_agents: 10,
                    }],
                },
                sample_started_at: now,
                valid_until: now + Duration::from_secs(600),
            }),
            now,
        )
        .unwrap();
    routing
}

/// A write-concern failure: the server applied the write but replies
/// without waiting for majority, so the outcome is ambiguous.
fn ambiguous() -> Document {
    doc! { "code": 64, "codeName": "WriteConcernFailed", "errmsg": "fixture ambiguity" }
}

/// One command the store's client sent or received, in driver order.
#[derive(Clone, Debug)]
struct Command {
    at: std::time::Instant,
    event: &'static str,
    name: String,
    detail: Document,
}

fn command(event: CommandEvent) -> Command {
    let (event, name, detail) = match event {
        CommandEvent::Started(started) => {
            let retry = started.command.get("txnNumber").cloned();
            let detail = doc! { "txnNumber": retry.unwrap_or(Bson::Null) };
            ("started", started.command_name, detail)
        }
        CommandEvent::Succeeded(succeeded) => {
            let reply = &succeeded.reply;
            let field = |name: &str| reply.get(name).cloned().unwrap_or(Bson::Null);
            let detail = doc! {
                "n": field("n"),
                "nModified": field("nModified"),
                "writeConcernError": field("writeConcernError"),
            };
            ("succeeded", succeeded.command_name, detail)
        }
        CommandEvent::Failed(failed) => {
            let failure = failed.failure.to_string();
            ("failed", failed.command_name, doc! { "failure": failure })
        }
        _ => ("other", String::new(), Document::new()),
    };
    Command {
        at: std::time::Instant::now(),
        event,
        name,
        detail,
    }
}

struct Fixture {
    client: Client,
    plain: Client,
    commands: Arc<std::sync::Mutex<Vec<Command>>>,
    app: String,
    name: String,
    store: Arc<MongoSandboxStore>,
    parent: Sandbox,
    port: ReceiverGatePort,
}

impl Fixture {
    async fn new() -> Self {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
            .expect("CHRONO_TEST_MONGODB_URI must name a MongoDB replica set");
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        let app = format!("renewal-{}", uuid::Uuid::new_v4().simple());
        options.app_name = Some(app.clone());
        let commands = Arc::new(std::sync::Mutex::new(Vec::new()));
        options.command_event_handler = Some(EventHandler::callback({
            let commands = commands.clone();
            move |event| commands.lock().unwrap().push(command(event))
        }));
        let client = Client::with_options(options).unwrap();
        // Unaffected by failpoints, which match the fixture's app name.
        let plain = Client::with_uri_str(&uri).await.unwrap();
        let name = format!("cma_receiver_renewal_{}", uuid::Uuid::new_v4().simple());
        let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
        let parent = active_parent();
        store.create_sandbox(parent.clone()).await.unwrap();
        // Admitted Sandbox rows carry their shard, which receiver grants match.
        client
            .database(&name)
            .collection::<Document>("sandboxes")
            .update_one(
                doc! { "_id": parent.id.as_str() },
                doc! { "$set": { "shard_id": i32::from(sandbox_shard_id(parent.id.as_str())) } },
            )
            .await
            .unwrap();
        let parent = store.get_sandbox(&parent.id).await.unwrap().unwrap();
        Self {
            client,
            plain,
            commands,
            app,
            name,
            store,
            parent,
            port: ReceiverGatePort::new(handle()),
        }
    }

    fn rows(&self) -> Collection<Document> {
        self.client.database(&self.name).collection("sandboxes")
    }

    async fn grant(&self) -> Document {
        self.rows()
            .find_one(doc! { "_id": self.parent.id.as_str() })
            .await
            .unwrap()
            .unwrap()
    }

    fn custody(
        &self,
        receiver: Arc<dyn SandboxEpochReceiver>,
        member: &str,
    ) -> DurableSandboxReceiverCustody {
        DurableSandboxReceiverCustody::new(
            Arc::new(MongoOperationGrant {
                store: self.store.clone(),
                routing: member_routing(member),
            }),
            receiver,
        )
    }

    /// Fail the store's next `times` update activations, and return how many
    /// times the failpoint was entered before.
    async fn fail_updates(&self, times: i32, data: Document) -> i64 {
        let mut data = data;
        data.insert("appName", self.app.clone());
        data.insert("failCommands", ["update"]);
        let reply = self
            .plain
            .database("admin")
            .run_command(doc! {
                "configureFailPoint": "failCommand",
                "mode": { "times": times },
                "data": data,
            })
            .await
            .unwrap();
        match reply.get("count") {
            Some(Bson::Int32(count)) => i64::from(*count),
            Some(Bson::Int64(count)) => *count,
            other => panic!("configureFailPoint count: {other:?}"),
        }
    }

    /// Wait until the failpoint has been entered `times` times in all.
    async fn wait_for_failpoint(&self, times: i64) {
        self.plain
            .database("admin")
            .run_command(doc! {
                "waitForFailPoint": "failCommand",
                "timesEntered": times,
                "maxTimeMS": 10_000,
            })
            .await
            .unwrap();
    }

    async fn clear_failpoint(&self) {
        self.plain
            .database("admin")
            .run_command(doc! { "configureFailPoint": "failCommand", "mode": "off" })
            .await
            .unwrap();
    }

    async fn majority_grant(&self) -> Document {
        self.plain
            .database(&self.name)
            .collection_with_options::<Document>(
                "sandboxes",
                CollectionOptions::builder()
                    .read_concern(ReadConcern::majority())
                    .build(),
            )
            .find_one(doc! { "_id": self.parent.id.as_str() })
            .await
            .unwrap()
            .unwrap()
    }

    async fn server_now_ms(&self) -> i64 {
        self.plain
            .database("admin")
            .run_command(doc! { "hello": 1 })
            .await
            .unwrap()
            .get_datetime("localTime")
            .unwrap()
            .timestamp_millis()
    }

    /// Renew member-a's epoch 1 grant without a failpoint, so it is live for
    /// a full grant, and return its majority-committed expiry.
    async fn refresh(&self) -> i64 {
        let routing = member_routing("member-a");
        let view = routing.snapshot(Instant::now()).unwrap();
        let renewed = self
            .store
            .renew_active_receiver(
                &view.work_scope().unwrap(),
                &self.parent,
                1,
                ActiveReceiverPurpose::Workspace,
            )
            .await
            .unwrap()
            .expect("a plain renewal extends the grant");
        let (_, epoch, expiry) = receiver_of(&self.majority_grant().await);
        assert_eq!((renewed.owner_epoch, epoch), (1, 1));
        assert!(renewed.expires_at_ms <= expiry);
        expiry
    }

    /// Extend this member's grant at `epoch` with a majority write from a
    /// client the failpoint does not match.
    async fn extend_majority(&self, member: &str, epoch: i64, expires_at_ms: i64) {
        let write = self
            .plain
            .database(&self.name)
            .collection_with_options::<Document>(
                "sandboxes",
                CollectionOptions::builder()
                    .write_concern(WriteConcern::majority())
                    .build(),
            )
            .update_one(
                doc! {
                    "_id": self.parent.id.as_str(),
                    "active_credential_receiver.member": member,
                    "active_credential_receiver.epoch": epoch,
                },
                doc! { "$set": { "active_credential_receiver.expires_at_ms": expires_at_ms } },
            )
            .await
            .unwrap();
        assert_eq!(write.matched_count, 1);
    }

    async fn drop(self) {
        self.client.database(&self.name).drop().await.unwrap();
    }
}

fn receiver_of(row: &Document) -> (String, i64, i64) {
    let grant = row.get_document("active_credential_receiver").unwrap();
    (
        grant.get_str("member").unwrap().to_owned(),
        grant.get_i64("epoch").unwrap(),
        grant.get_i64("expires_at_ms").unwrap(),
    )
}

/// Run `duration` of owner-gated work, renewing through `custody`.
async fn renewing_send(
    custody: &DurableSandboxReceiverCustody,
    scope: &WorkScope<'_>,
    port: &ReceiverGatePort,
    receiver: &RenewableSandboxReceiver,
    duration: Duration,
) -> Option<Result<(), layer3_adapter::AdapterError>> {
    let runtime = receiver.receiver().acknowledgement.owner.runtime.clone();
    receiver
        .receiver()
        .send_renewing(
            &handle(),
            port.effect(&runtime, "workspace", duration),
            move |previous| async move {
                custody
                    .renew_workspace_receiver(scope, receiver, previous)
                    .await
                    .ok()
                    .flatten()
            },
        )
        .await
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn workspace_receiver_renews_past_both_leases_at_one_epoch() {
    let fixture = Fixture::new().await;
    let custody = fixture.custody(Arc::new(fixture.port.clone()), "member-a");
    let routing = member_routing("member-a");
    let view = routing.snapshot(Instant::now()).unwrap();
    let scope = view.work_scope().unwrap();
    let receiver = custody
        .confirm_renewable_workspace_receiver(&scope, &fixture.parent)
        .await
        .unwrap()
        .expect("the Active receiver is reserved and confirmed");
    let (member, epoch, first_expiry) = receiver_of(&fixture.grant().await);
    assert_eq!((member.as_str(), epoch), ("member-a", 1));
    let started = Instant::now();

    let reply = renewing_send(&custody, &scope, &fixture.port, &receiver, SLOW).await;

    assert!(matches!(reply, Some(Ok(()))), "{reply:?}");
    assert!(started.elapsed() >= SLOW);
    let effects = gate_effects(&fixture.port);
    assert_eq!(effects.len(), 1);
    assert_eq!((effects[0].0, effects[0].3), (1, true));
    // One epoch throughout; the durable grant outlived its first horizon.
    let row = fixture.grant().await;
    assert_eq!(row.get_i64("owner_epoch").unwrap(), 1);
    let (member, epoch, expiry) = receiver_of(&row);
    assert_eq!((member.as_str(), epoch), ("member-a", 1));
    // The effect outlived the first 3 s horizon; renewal kept the grant live.
    assert!(SLOW > Duration::from_millis(3_000));
    assert!(expiry - first_expiry >= 2_000, "{first_expiry} -> {expiry}");
    let confirmations = fixture
        .port
        .events()
        .into_iter()
        .filter(|event| matches!(event, GateEvent::Confirmed { .. }))
        .count();
    assert!(confirmations >= 10, "{confirmations}");
    assert!(fixture.port.events().iter().all(|event| match event {
        GateEvent::Confirmed { member, epoch, .. } => member == "member-a" && *epoch == 1,
        GateEvent::Effect { .. } => true,
    }));
    fixture.drop().await;
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn renewal_reports_only_an_applied_extension() {
    let fixture = Fixture::new().await;
    let routing = member_routing("member-a");
    let view = routing.snapshot(Instant::now()).unwrap();
    let scope = view.work_scope().unwrap();
    let purpose = ActiveReceiverPurpose::Workspace;
    let reserved = fixture
        .store
        .reserve_active_credential_receiver(&scope, &fixture.parent, 0, purpose)
        .await
        .unwrap()
        .unwrap();
    let renew = || {
        fixture
            .store
            .renew_active_receiver(&scope, &fixture.parent, reserved.owner_epoch, purpose)
    };

    // A refused write is a loss, and the live incumbent keeps its old bytes.
    let before = fixture.grant().await;
    fixture
        .fail_updates(1, doc! { "errorCode": 2, "errmsg": "fixture refusal" })
        .await;
    assert!(renew().await.unwrap().is_none());
    fixture.clear_failpoint().await;
    assert_eq!(fixture.grant().await, before);

    // An ambiguous write that did not apply is a loss: old bytes are no proof.
    // Both the write and its retryable-write retry lose their connection.
    fixture
        .fail_updates(2, doc! { "closeConnection": true })
        .await;
    assert!(renew().await.unwrap().is_none());
    fixture.clear_failpoint().await;
    assert_eq!(fixture.grant().await, before);

    // The ambiguous arms each start on a fresh live grant at the same epoch.
    let incumbent = fixture.refresh().await;

    // An ambiguous write the server applied but has not yet made majority
    // visible: a write-concern error is returned without waiting for
    // majority. The majority readback may not see it, and then reports a
    // loss. Old bytes are never reported as a renewal.
    fixture
        .fail_updates(1, doc! { "writeConcernError": ambiguous() })
        .await;
    let outcome = renew().await.unwrap();
    fixture.clear_failpoint().await;
    let local = receiver_of(&fixture.grant().await).2;
    let majority = receiver_of(&fixture.majority_grant().await).2;
    println!(
        "ambiguous-unconfirmed: outcome={outcome:?} incumbent={incumbent} \
         local={local} majority_now={majority} server_now_ms={}",
        fixture.server_now_ms().await
    );
    assert!(local > incumbent, "the server applied the write");
    if let Some(grant) = outcome {
        assert!(grant.expires_at_ms > incumbent);
        assert_eq!(grant.owner_epoch, 1);
    }

    // An ambiguous write is renewed when a majority read proves the grant
    // now expires past both the incumbent and the request. The renewal's
    // update is held in the failpoint while a majority write of the same
    // member's grant extends it; the held update then matches that grant,
    // changes nothing, and replies with a write-concern error.
    let incumbent = fixture.refresh().await;
    // The hold and the write-concern error each take one activation.
    let entered = fixture
        .fail_updates(
            2,
            doc! { "blockConnection": true, "blockTimeMS": 1_500, "writeConcernError": ambiguous() },
        )
        .await;
    fixture.commands.lock().unwrap().clear();
    let pending = tokio::spawn({
        let store = fixture.store.clone();
        let parent = fixture.parent.clone();
        async move {
            let routing = member_routing("member-a");
            let view = routing.snapshot(Instant::now()).unwrap();
            let scope = view.work_scope().unwrap();
            store
                .renew_active_receiver(&scope, &parent, 1, purpose)
                .await
        }
    });
    // The renewal's update has entered the failpoint and is held there.
    fixture.wait_for_failpoint(entered + 1).await;
    let extended = incumbent + 60_000;
    fixture.extend_majority("member-a", 1, extended).await;
    let committed_at = std::time::Instant::now();
    assert_eq!(
        receiver_of(&fixture.majority_grant().await).2,
        extended,
        "the extension is majority-committed while the renewal is held"
    );
    let outcome = pending.await.unwrap().unwrap();
    fixture.clear_failpoint().await;
    let commands = std::mem::take(&mut *fixture.commands.lock().unwrap());
    for command in &commands {
        println!("ambiguous-proved command: {command:?}");
    }
    println!(
        "ambiguous-proved: outcome={outcome:?} incumbent={incumbent} extended={extended} \
         majority_now={} server_now_ms={}",
        receiver_of(&fixture.majority_grant().await).2,
        fixture.server_now_ms().await
    );
    // One update was sent and not retried. It matched the extended grant,
    // changed nothing, and carried the write-concern error.
    let updates = |event: &str| {
        commands
            .iter()
            .filter(|command| command.name == "update" && command.event == event)
            .collect::<Vec<_>>()
    };
    assert_eq!(updates("started").len(), 1, "the update was not retried");
    assert!(updates("failed").is_empty());
    let replies = updates("succeeded");
    assert_eq!(replies.len(), 1, "one update reply: {commands:?}");
    let reply = replies[0];
    assert_eq!(reply.detail.get_i32("n").unwrap(), 1);
    assert_eq!(reply.detail.get_i32("nModified").unwrap(), 0);
    let error = reply.detail.get_document("writeConcernError").unwrap();
    assert_eq!(error.get_i32("code").unwrap(), 64);
    assert!(
        committed_at < reply.at,
        "the extension committed while held"
    );
    // The readback follows the reply, after the extension was committed.
    let readback = commands
        .iter()
        .find(|command| command.event == "started" && command.at > reply.at)
        .expect("the ambiguous write is read back");
    assert_eq!(readback.name, "aggregate");
    assert!(committed_at < readback.at);
    let proved = outcome.expect("the majority-proved extension is a renewal");
    assert_eq!(proved.owner_epoch, 1);
    assert!(proved.expires_at_ms > incumbent);
    assert_eq!(proved.expires_at_ms, extended);

    fixture.drop().await;
}

/// Loses the Mongo grant to member-b on the chosen challenge, which follows
/// that renewal's preproof and precedes its acknowledgement.
struct LosingReceiver {
    port: ReceiverGatePort,
    lose_on_challenge: usize,
    challenges: AtomicUsize,
    store: Arc<MongoSandboxStore>,
    rows: Collection<Document>,
    parent: Sandbox,
    lost_at: std::sync::Mutex<Option<Instant>>,
}

#[async_trait::async_trait]
impl SandboxEpochReceiver for LosingReceiver {
    async fn challenge(
        &self,
        handle: &RuntimeHandle,
        owner: &SandboxTransportOwner,
        _startup_receiver: bool,
    ) -> Result<SandboxOwnerChallenge, SandboxStoreError> {
        if self.challenges.fetch_add(1, Ordering::SeqCst) + 1 == self.lose_on_challenge {
            self.rows
                .update_one(
                    doc! { "_id": self.parent.id.as_str() },
                    doc! { "$set": { "active_credential_receiver.expires_at_ms": 0_i64 } },
                )
                .await
                .unwrap();
            let routing = member_routing("member-b");
            let view = routing.snapshot(Instant::now()).unwrap();
            let scope = view.work_scope().unwrap();
            let successor = self
                .store
                .reserve_active_credential_receiver(
                    &scope,
                    &self.parent,
                    1,
                    ActiveReceiverPurpose::Workspace,
                )
                .await
                .unwrap()
                .expect("member-b reserves the next epoch");
            assert_eq!(successor.owner_epoch, 2);
            *self.lost_at.lock().unwrap() = Some(Instant::now());
        }
        self.port.challenge(handle, owner, _startup_receiver).await
    }

    async fn confirm(
        &self,
        handle: &RuntimeHandle,
        confirmation: &SandboxOwnerConfirmation,
    ) -> Result<SandboxOwnerAcknowledgement, SandboxStoreError> {
        self.port.confirm(handle, confirmation).await
    }
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn ownership_loss_between_preproof_and_acknowledgement_aborts_and_serializes() {
    let fixture = Fixture::new().await;
    let losing = Arc::new(LosingReceiver {
        port: fixture.port.clone(),
        // The initial confirmation, the first renewal, then the second.
        lose_on_challenge: 3,
        challenges: AtomicUsize::new(0),
        store: fixture.store.clone(),
        rows: fixture.rows(),
        parent: fixture.parent.clone(),
        lost_at: Default::default(),
    });
    let custody = fixture.custody(losing.clone(), "member-a");
    let routing_a = member_routing("member-a");
    let view = routing_a.snapshot(Instant::now()).unwrap();
    let scope = view.work_scope().unwrap();
    let receiver = custody
        .confirm_renewable_workspace_receiver(&scope, &fixture.parent)
        .await
        .unwrap()
        .unwrap();
    let started = Instant::now();

    let reply = renewing_send(
        &custody,
        &scope,
        &fixture.port,
        &receiver,
        Duration::from_millis(3_500),
    )
    .await;

    // The stale attempt published nothing and ended within a lease of the loss.
    assert!(reply.is_none());
    let aborted = Instant::now();
    let lost_at = losing.lost_at.lock().unwrap().expect("the grant was lost");
    assert!(aborted.duration_since(lost_at) <= Duration::from_secs(1));
    let row = fixture.grant().await;
    assert_eq!(row.get_i64("owner_epoch").unwrap(), 2);
    assert_eq!(receiver_of(&row).0, "member-b");

    // The successor confirms its own epoch through Mongo and the runtime.
    let successor_custody = fixture.custody(Arc::new(fixture.port.clone()), "member-b");
    let routing_b = member_routing("member-b");
    let view_b = routing_b.snapshot(Instant::now()).unwrap();
    let scope_b = view_b.work_scope().unwrap();
    let successor = loop {
        let parent = fixture
            .store
            .get_sandbox(&fixture.parent.id)
            .await
            .unwrap()
            .unwrap();
        if let Ok(Some(successor)) = successor_custody
            .confirm_renewable_workspace_receiver(&scope_b, &parent)
            .await
        {
            break successor;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    let runtime = successor.receiver().acknowledgement.owner.runtime.clone();
    let successor_reply = successor
        .receiver()
        .send(
            &handle(),
            fixture
                .port
                .effect(&runtime, "successor", Duration::from_millis(10)),
        )
        .await;
    assert!(matches!(successor_reply, Some(Ok(()))));

    let events = fixture.port.events();
    let (old_end, old_replied) = events
        .iter()
        .find_map(|event| match event {
            GateEvent::Effect {
                label: "workspace",
                ended,
                replied,
                ..
            } => Some((*ended, *replied)),
            _ => None,
        })
        .unwrap();
    assert!(old_end >= started + Duration::from_millis(3_500));
    assert!(!old_replied);
    // The in-flight confirmation refreshed the old owner after the loss.
    assert!(events.iter().any(|event| matches!(
        event,
        GateEvent::Confirmed { member, epoch: 1, refresh: true, at }
            if member == "member-a" && *at >= lost_at
    )));
    // The successor's first ownership change and effect waited for the old one.
    let successor_confirmed = events
        .iter()
        .find_map(|event| match event {
            GateEvent::Confirmed {
                member,
                refresh: false,
                at,
                ..
            } if member == "member-b" => Some(*at),
            _ => None,
        })
        .unwrap();
    assert!(successor_confirmed >= old_end);
    let successor_started = events
        .iter()
        .find_map(|event| match event {
            GateEvent::Effect {
                label: "successor",
                started,
                ..
            } => Some(*started),
            _ => None,
        })
        .unwrap();
    assert!(successor_started >= old_end, "effects overlapped");
    fixture.drop().await;
}

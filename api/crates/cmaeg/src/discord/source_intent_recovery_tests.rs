use super::*;
use crate::discord::{
    dispatch_fixture::Setup,
    journal_model::{Inbox, Lease},
    normalization_tests::raw,
    status::{FailureCode, NativeDiscordConnectionStatus, Outcome},
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use tokio::{net::TcpListener, task::JoinHandle, time};
use tokio_tungstenite::{
    tungstenite::{protocol::CloseFrame, Message},
    WebSocketStream,
};

type Socket = WebSocketStream<tokio::net::TcpStream>;

struct Recovery {
    setup: Setup,
    listener: TcpListener,
    revision: String,
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl Recovery {
    async fn start() -> Self {
        let setup = Setup::new(true).await;
        setup.journal.release().await.unwrap();
        let fixture = &setup.fixture;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut api = fixture.api.clone();
        api.fixture_gateway = Some(
            format!("ws://{}", listener.local_addr().unwrap())
                .parse()
                .unwrap(),
        );
        let port = Arc::new(Production {
            membership: None,
            selection: setup.selection.clone(),
            routing: setup.state.routed.clone().unwrap(),
            records: fixture.records(),
            keys: fixture.keys(),
            resolver: setup.state.resolver.clone(),
            api,
            activity: setup.state.activity.clone(),
        });
        let revision = port.revision(&fixture.record).await.unwrap();
        let (stop, stopped) = watch::channel(false);
        let task = tokio::spawn(source_worker::run(
            port,
            fixture.record.clone(),
            stopped,
            Timing::default(),
            setup.selection.status(),
        ));
        let recovery = Self {
            setup,
            listener,
            revision,
            stop,
            task,
        };
        let mut socket = recovery.identify().await;
        socket
            .send(Message::Close(Some(CloseFrame {
                code: 4014.into(),
                reason: "disallowed intents".into(),
            })))
            .await
            .unwrap();
        time::timeout(Duration::from_secs(3), async {
            while let Some(Ok(message)) = socket.next().await {
                if message.is_close() {
                    return;
                }
            }
            panic!("4014 must complete the close handshake");
        })
        .await
        .unwrap();
        drop(socket);
        let status = recovery
            .wait_for(|status| status.outcome == Outcome::Retrying)
            .await;
        assert_eq!(
            status.last_failure_code,
            Some(FailureCode::DisallowedIntents)
        );
        assert!(status.retry_at.is_some());
        assert_eq!(status.lease, "released");
        assert_eq!(recovery.probes(), 0);
        recovery
    }

    async fn identify(&self) -> Socket {
        time::timeout(Duration::from_secs(3), async {
            let (stream, _) = self.listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
            send(
                &mut socket,
                json!({"op":10,"d":{"heartbeat_interval":120_000}}),
            )
            .await;
            let command = socket.next().await.unwrap().unwrap().into_text().unwrap();
            let command: Value = serde_json::from_str(&command).unwrap();
            assert_eq!(command["op"], 2);
            assert_eq!(command["d"]["intents"], 37377);
            assert_eq!(
                command["d"]["token"].as_str(),
                Some(super::super::journal_fixture::TOKEN)
            );
            socket
        })
        .await
        .unwrap_or_else(|_| {
            let status = self
                .setup
                .selection
                .status()
                .view(&self.setup.fixture.record, Some(&self.revision));
            panic!(
                "expected Discord Identify after {} probes: {status:?}",
                self.probes()
            )
        })
    }

    async fn wait_for(
        &self,
        condition: impl Fn(&NativeDiscordConnectionStatus) -> bool,
    ) -> NativeDiscordConnectionStatus {
        time::timeout(Duration::from_secs(3), async {
            loop {
                let status = self
                    .setup
                    .selection
                    .status()
                    .view(&self.setup.fixture.record, Some(&self.revision));
                if condition(&status) {
                    break status;
                }
                time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("expected native Discord connection status")
    }

    fn probes(&self) -> usize {
        self.setup
            .fixture
            .memory
            .application_calls
            .load(Ordering::SeqCst)
    }

    fn application(&self, body: Value) {
        *self.setup.fixture.memory.application.lock().unwrap() = body;
    }

    async fn expect_refusal(&self, probes: usize) {
        let status = self
            .wait_for(|status| self.probes() == probes && status.outcome == Outcome::Retrying)
            .await;
        assert_eq!(
            status.last_failure_code,
            Some(FailureCode::DisallowedIntents)
        );
        assert_eq!(status.identify, "not_attempted");
        assert!(status.retry_at.is_some());
    }

    async fn lease(&self) -> (Lease, u64) {
        self.setup
            .fixture
            .store
            .load::<Lease>(&self.setup.journal.id, false)
            .await
            .unwrap()
            .unwrap()
    }

    async fn stop(self) {
        self.stop.send(true).unwrap();
        time::timeout(Duration::from_secs(3), self.task)
            .await
            .unwrap()
            .unwrap();
    }
}

async fn send(socket: &mut Socket, frame: Value) {
    socket.send(Message::Text(frame.to_string())).await.unwrap();
}

async fn elapse(seconds: u64) {
    // Keep socket and HTTP I/O on real time. Advance only the worker's timers.
    time::pause();
    time::advance(Duration::from_secs(seconds)).await;
    time::resume();
}

#[tokio::test]
async fn same_source_recovers_full_or_limited_intent_and_commits_a_dm() {
    for flag in [1 << 19, 1 << 18] {
        let recovery = Recovery::start().await;
        let fixture = &recovery.setup.fixture;
        let (before, version) = recovery.lease().await;
        assert_eq!(before.lease_until, 0);
        assert!(before.checkpoint.is_none());
        assert_eq!(before.remaining, 9);

        elapse(9).await;
        assert_eq!(recovery.probes(), 0);
        elapse(1).await;
        recovery.expect_refusal(1).await;
        recovery.application(json!({"flags": "indeterminate"}));
        elapse(19).await;
        assert_eq!(recovery.probes(), 1);
        elapse(1).await;
        recovery.expect_refusal(2).await;
        assert_eq!(recovery.lease().await.1, version);

        recovery.application(json!({"flags": flag}));
        // Advancing the worker's retry timer leaves the journal's real
        // wall-clock Identify bucket in force.
        elapse(40).await;
        recovery
            .wait_for(|status| {
                status.outcome == Outcome::Retrying
                    && status.last_failure_code == Some(FailureCode::IdentifyBucketWait)
            })
            .await;
        assert_eq!(recovery.probes(), 3);
        assert_eq!(recovery.lease().await.0.remaining, 9);
        time::sleep(Duration::from_secs(5)).await;
        elapse(60).await;
        let mut socket = recovery.identify().await;
        assert_eq!(recovery.probes(), 4);
        send(
            &mut socket,
            json!({"op":0,"s":1,"t":"READY","d":{
                "session_id":"recovered","resume_gateway_url":"wss://gateway.discord.gg/",
                "user":{"id":"77","bot":true}
            }}),
        )
        .await;
        let mut dm = raw();
        let message_id = fixture.message_id();
        dm["id"] = json!(message_id);
        send(
            &mut socket,
            json!({"op":0,"s":2,"t":"MESSAGE_CREATE","d":dm}),
        )
        .await;
        recovery
            .wait_for(|status| {
                status.ready == Some(true) && status.last_event_committed_at.is_some()
            })
            .await;
        let (lease, _) = recovery.lease().await;
        assert_eq!(lease.remaining, 8);
        assert_eq!(lease.revision, before.revision);
        assert_eq!(lease.channel_record, before.channel_record);
        assert_eq!(lease.checkpoint.unwrap().sequence, 2);
        let inbox = crate::connections::store::index_id(
            "discord-native-message-v1",
            &[&fixture.record, "77", &message_id],
        );
        let (inbox, _) = fixture
            .store
            .load::<Inbox>(&inbox, true)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(inbox.source_revision, before.revision);
        assert_eq!(inbox.message_id, message_id);
        let shutdown = tokio::spawn(recovery.stop());
        time::timeout(Duration::from_secs(3), async {
            while let Some(Ok(message)) = socket.next().await {
                if message.is_close() {
                    let result = socket.flush().await;
                    assert!(matches!(
                        result,
                        Ok(()) | Err(tokio_tungstenite::tungstenite::Error::ConnectionClosed)
                    ));
                    return;
                }
            }
            panic!("shutdown must close the recovered socket");
        })
        .await
        .unwrap();
        drop(socket);
        shutdown.await.unwrap();
    }
}

#[tokio::test]
async fn competing_holder_cannot_be_displaced_and_grant_is_rechecked_after_wait() {
    let recovery = Recovery::start().await;
    let fixture = &recovery.setup.fixture;
    let holder = fixture.acquire().await.unwrap();
    let (before, version) = recovery.lease().await;
    recovery.application(json!({"flags": 1 << 18}));
    elapse(10).await;
    recovery
        .wait_for(|status| {
            status.outcome == Outcome::Retrying
                && status.last_failure_code == Some(FailureCode::LeaseContended)
        })
        .await;
    assert_eq!(recovery.probes(), 1);
    assert_eq!(recovery.lease().await.1, version);
    assert_eq!(before.remaining, 9);

    recovery.application(json!({"flags": 0}));
    holder.release().await.unwrap();
    let released_version = recovery.lease().await.1;
    elapse(30).await;
    recovery.expect_refusal(2).await;
    assert_eq!(recovery.lease().await.1, released_version);

    // Removing the channel's routing also prevents an entitled source from
    // taking a lease. It is rejected by the usual current-eligibility check.
    recovery.application(json!({"flags": 1 << 18}));
    let mut revoked = recovery.setup.channel.clone();
    revoked.routing = None;
    fixture.replace(&revoked);
    elapse(10).await;
    recovery
        .wait_for(|status| {
            status.outcome == Outcome::Retrying
                && status.last_failure_code == Some(FailureCode::InvalidConfiguration)
        })
        .await;
    assert_eq!(recovery.probes(), 2);
    assert_eq!(recovery.lease().await.1, released_version);
    recovery.stop().await;
}

use std::future::Future;
use std::time::Duration;

use redis::{
    aio::{AsyncPushSender, MultiplexedConnection, SendError},
    AsyncConnectionConfig, ConnectionAddr, IntoConnectionInfo, ProtocolVersion, PushInfo, PushKind,
    Value,
};
use tokio::{
    sync::mpsc,
    time::{self, Instant, MissedTickBehavior},
};

use crate::{
    breaker::{bounded_millis, initial_retry, may_publish, retry_after_failure, retry_wait},
    config::{endpoint_length_allowed, endpoint_mode_allowed, EndpointMode},
    keyspace::{channel, AddressPart},
    wake::{encode, topic_wake, wake_deadline, WakeEvent},
};

const CONNECT_TIMEOUT: Duration = Duration::from_millis(250);
const COMMAND_TIMEOUT: Duration = Duration::from_millis(90);
const PUBLISH_QUEUE: usize = 64;
const SUBSCRIBE_QUEUE: usize = 16;
const PING_INTERVAL: Duration = Duration::from_secs(5);

/// The endpoint is retained by the client and never included in an error.
pub struct WakeConfig {
    client: redis::Client,
    scope: AddressPart,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WakeConfigError {
    Address,
    Endpoint,
}

impl WakeConfig {
    // formal: blocked — Redis IntoConnectionInfo parses the endpoint after the checked scope and length. The transport rule gates the decoded mode. | endpoint_validation_is_offline_and_returns_redacted_errors
    pub fn parse(endpoint: &str, scope: &str) -> Result<Self, WakeConfigError> {
        let scope = AddressPart::parse(scope).ok_or(WakeConfigError::Address)?;
        if !endpoint_length_allowed(endpoint.len()) {
            return Err(WakeConfigError::Endpoint);
        }
        let info = endpoint
            .into_connection_info()
            .map_err(|_| WakeConfigError::Endpoint)?;
        let mode = match info.addr() {
            ConnectionAddr::Tcp(..) => EndpointMode::Tcp,
            ConnectionAddr::TcpTls {
                insecure: false, ..
            } => EndpointMode::VerifiedTls,
            _ => EndpointMode::Unsupported,
        };
        if !endpoint_mode_allowed(mode) {
            return Err(WakeConfigError::Endpoint);
        }
        let settings = info
            .redis_settings()
            .clone()
            .set_protocol(ProtocolVersion::RESP3);
        let client = redis::Client::open(info.set_redis_settings(settings))
            .map_err(|_| WakeConfigError::Endpoint)?;
        Ok(Self { client, scope })
    }

    // formal: blocked — Tokio mpsc allocates the fixed queue and Redis supplies the client handle. The driver keeps the checked topic and shard bound. | real_valkey_carries_only_scoped_bounded_discovery_and_recovers
    pub fn wake_pair(
        self,
        recipient: AddressPart,
        bucket_count: u16,
    ) -> (WakePublisher, WakeDriver) {
        let (sender, outgoing) = mpsc::channel(PUBLISH_QUEUE);
        (
            WakePublisher {
                scope: self.scope.clone(),
                bucket_count,
                sender,
            },
            WakeDriver {
                topic: channel(&self.scope, &recipient),
                bucket_count,
                client: self.client,
                outgoing,
            },
        )
    }
}

struct Publish {
    topic: String,
    bytes: [u8; 4],
    deadline: Instant,
}

/// Nonblocking best-effort publication from a post-commit caller.
#[derive(Clone)]
pub struct WakePublisher {
    scope: AddressPart,
    bucket_count: u16,
    sender: mpsc::Sender<Publish>,
}

impl WakePublisher {
    // formal: blocked — Tokio Instant supplies the delivery deadline and mpsc try_send submits the checked frame without waiting. | real_valkey_carries_only_scoped_bounded_discovery_and_recovers
    pub fn offer(&self, recipient: &AddressPart, shard: u16) {
        let Some(bytes) = encode(shard, self.bucket_count) else {
            record("invalid_shard");
            return;
        };
        let outcome = self.sender.try_send(Publish {
            topic: channel(&self.scope, recipient),
            bytes,
            deadline: Instant::now() + COMMAND_TIMEOUT,
        });
        if outcome.is_err() {
            record("publish_drop");
        }
    }
}

/// Owns the optional Redis connections and bounded local queues.
pub struct WakeDriver {
    topic: String,
    bucket_count: u16,
    client: redis::Client,
    outgoing: mpsc::Receiver<Publish>,
}

impl WakeDriver {
    // formal: blocked — Tokio runs the two optional network effects and cancels both when the caller's stop future resolves. | missing_transport_keeps_the_producer_nonblocking_and_stops
    pub async fn run(self, mut notify: impl FnMut(WakeEvent), stop: impl Future<Output = ()>) {
        let Self {
            topic,
            bucket_count,
            client,
            outgoing,
        } = self;
        tokio::select! {
            biased;
            () = stop => {}
            _ = async {
                tokio::join!(
                    publish_loop(&client, outgoing),
                    subscribe_loop(&client, topic, bucket_count, &mut notify),
                )
            } => {}
        }
    }
}

// formal: blocked — Tokio and Redis supply socket, timeout and queue observations. may_publish checks the sampled queue window and retry deadline. | real_valkey_carries_only_scoped_bounded_discovery_and_recovers
async fn publish_loop(client: &redis::Client, mut outgoing: mpsc::Receiver<Publish>) {
    let origin = Instant::now();
    let mut connection = None;
    let mut retry = initial_retry();
    while let Some(message) = outgoing.recv().await {
        let remaining = message.deadline.saturating_duration_since(Instant::now());
        if !may_publish(remaining.as_nanos(), millis(origin), retry.due_at) {
            record("publish_drop");
            continue;
        }
        match time::timeout_at(message.deadline, publish(client, &mut connection, &message)).await {
            Ok(Ok(())) => {
                retry = initial_retry();
                record("published");
            }
            _ => {
                connection = None;
                retry = retry_after_failure(millis(origin), retry.delay_ms);
                record("publish_unavailable");
            }
        }
    }
}

// formal: blocked — The Redis client opens one multiplexed connection and publishes the checked message once. | real_valkey_carries_only_scoped_bounded_discovery_and_recovers
async fn publish(
    client: &redis::Client,
    connection: &mut Option<MultiplexedConnection>,
    message: &Publish,
) -> redis::RedisResult<()> {
    if connection.is_none() {
        *connection = Some(
            client
                .get_multiplexed_async_connection_with_config(&connection_config())
                .await?,
        );
    }
    let connection = connection.as_mut().expect("connection established above");
    redis::cmd("PUBLISH")
        .arg(&message.topic)
        .arg(message.bytes.as_slice())
        .query_async::<u64>(connection)
        .await
        .map(|_| ())
}

// formal: blocked — Redis AsyncConnectionConfig builds the socket settings from fixed connection, response and queue bounds. | real_valkey_carries_only_scoped_bounded_discovery_and_recovers
fn connection_config() -> AsyncConnectionConfig {
    AsyncConnectionConfig::new()
        .set_connection_timeout(Some(CONNECT_TIMEOUT))
        .set_response_timeout(Some(COMMAND_TIMEOUT))
        .set_pipeline_buffer_size(1)
}

// formal: blocked — Redis supplies the subscription acknowledgement and Tokio applies the checked socket backoff. | real_valkey_carries_only_scoped_bounded_discovery_and_recovers
async fn subscribe_loop(
    client: &redis::Client,
    topic: String,
    bucket_count: u16,
    notify: &mut impl FnMut(WakeEvent),
) {
    let origin = Instant::now();
    let mut retry = initial_retry();
    let mut next_wake = 0;
    loop {
        match retry_wait(millis(origin), retry.due_at) {
            Some(wait) => time::sleep(Duration::from_millis(wait)).await,
            None => std::future::pending::<()>().await,
        }
        match subscribe(client, &topic, bucket_count).await {
            Ok((connection, inbox)) => {
                retry = initial_retry();
                record("subscribed");
                notify(WakeEvent::Subscribed);
                receive(connection, inbox, origin, &mut next_wake, notify).await;
            }
            Err(_) => record("subscribe_unavailable"),
        }
        retry = retry_after_failure(millis(origin), retry.delay_ms);
    }
}

// formal: blocked — Redis subscribes the bounded push sender to the original scoped recipient topic. | real_valkey_carries_only_scoped_bounded_discovery_and_recovers
async fn subscribe(
    client: &redis::Client,
    topic: &str,
    bucket_count: u16,
) -> redis::RedisResult<(MultiplexedConnection, mpsc::Receiver<Feed>)> {
    let (sender, receiver) = mpsc::channel(SUBSCRIBE_QUEUE);
    let config = connection_config().set_push_sender(Inbox {
        sender,
        topic: topic.to_owned(),
        bucket_count,
    });
    let mut connection = client
        .get_multiplexed_async_connection_with_config(&config)
        .await?;
    connection.subscribe(topic).await?;
    Ok((connection, receiver))
}

// formal: blocked — Tokio receives network observations and wake_deadline admits the next checked notification. | real_valkey_carries_only_scoped_bounded_discovery_and_recovers
async fn receive(
    mut connection: MultiplexedConnection,
    mut inbox: mpsc::Receiver<Feed>,
    origin: Instant,
    next_wake: &mut u64,
    notify: &mut impl FnMut(WakeEvent),
) {
    let mut ping = time::interval_at(Instant::now() + PING_INTERVAL, PING_INTERVAL);
    ping.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            biased;
            _ = ping.tick() => {
                if redis::cmd("PING").query_async::<String>(&mut connection).await.is_err() {
                    return;
                }
            }
            item = inbox.recv() => match item {
                Some(Feed::Wake(shard)) => {
                    if let Some(next) = wake_deadline(millis(origin), *next_wake) {
                        *next_wake = next;
                        record("discovery_hint");
                        notify(WakeEvent::Discovery(shard));
                    }
                }
                Some(Feed::Disconnected) | None => return,
            }
        }
    }
}

enum Feed {
    Wake(u16),
    Disconnected,
}

struct Inbox {
    sender: mpsc::Sender<Feed>,
    topic: String,
    bucket_count: u16,
}

impl AsyncPushSender for Inbox {
    // formal: blocked — Redis RESP3 Value and Tokio try_send supply typed push and queue observations. topic_wake checks topic, frame and shard. | real_valkey_carries_only_scoped_bounded_discovery_and_recovers
    fn send(&self, info: PushInfo) -> Result<(), SendError> {
        let item = match info.kind {
            PushKind::Disconnection => Feed::Disconnected,
            PushKind::Message => {
                let [Value::BulkString(topic), Value::BulkString(bytes)] = info.data.as_slice()
                else {
                    return Ok(());
                };
                let Some(shard) =
                    topic_wake(topic, self.topic.as_bytes(), bytes, self.bucket_count)
                else {
                    return Ok(());
                };
                Feed::Wake(shard)
            }
            _ => return Ok(()),
        };
        match self.sender.try_send(item) {
            Ok(()) | Err(mpsc::error::TrySendError::Full(_)) => Ok(()),
            Err(mpsc::error::TrySendError::Closed(_)) => Err(SendError),
        }
    }
}

// formal: core — Read the original Tokio elapsed duration and apply the checked millisecond projection. | breaker::bounded_millis
fn millis(origin: Instant) -> u64 {
    bounded_millis(origin.elapsed().as_millis())
}

// formal: blocked — The metrics counter macro dispatches to the recorder using the fixed metric name and the supplied outcome label. | wake_offer_records_invalid_shard
fn record(outcome: &'static str) {
    metrics::counter!("cma_wake_transport_total", "outcome" => outcome).increment(1);
}

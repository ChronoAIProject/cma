//! Set CMA_TEST_VALKEY_URL to a disposable Valkey server with no other clients.
//! The test pauses the server, disconnects its subscriber, and shuts down
//! Valkey. The fixture supervisor must restart it on the same port after 1 s.

use std::time::Duration;

use cma_kit_redis::{AddressPart, WakeConfig, WakeDriver, WakeEvent, WakePublisher};
use redis::aio::MultiplexedConnection;
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinHandle,
    time::{sleep, timeout},
};

struct Driver {
    publisher: WakePublisher,
    events: mpsc::Receiver<WakeEvent>,
    halt: oneshot::Sender<()>,
    task: JoinHandle<()>,
}

impl Driver {
    fn start(endpoint: &str, scope: &str) -> Self {
        let recipient = AddressPart::parse("receiver-a").unwrap();
        let (publisher, driver) = WakeConfig::parse(endpoint, scope)
            .unwrap()
            .wake_pair(recipient, 1024);
        Self::spawn(publisher, driver)
    }

    fn spawn(publisher: WakePublisher, driver: WakeDriver) -> Self {
        let (notify, events) = mpsc::channel(128);
        let (halt, halted) = oneshot::channel();
        let task = tokio::spawn(run(driver, notify, halted));
        Self {
            publisher,
            events,
            halt,
            task,
        }
    }

    async fn next(&mut self) -> WakeEvent {
        timeout(Duration::from_secs(8), self.events.recv())
            .await
            .expect("expected a wake event")
            .expect("driver exited")
    }

    async fn silent(&mut self, duration: Duration) {
        assert!(
            timeout(duration, self.events.recv()).await.is_err(),
            "unexpected delivery or driver exit",
        );
    }

    async fn stop(self) {
        self.halt.send(()).unwrap();
        timeout(Duration::from_secs(1), self.task)
            .await
            .expect("stop must cancel outstanding effects")
            .unwrap();
    }
}

async fn run(driver: WakeDriver, notify: mpsc::Sender<WakeEvent>, halted: oneshot::Receiver<()>) {
    driver
        .run(|event| notify.try_send(event).unwrap(), async {
            drop(halted.await)
        })
        .await;
}

async fn publish(connection: &mut MultiplexedConnection, topic: &str, bytes: &[u8]) -> u64 {
    redis::cmd("PUBLISH")
        .arg(topic)
        .arg(bytes)
        .query_async(connection)
        .await
        .unwrap()
}

#[tokio::test]
async fn missing_transport_keeps_the_producer_nonblocking_and_stops() {
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut driver = Driver::start(&format!("redis://127.0.0.1:{port}"), "offline");
    let recipient = AddressPart::parse("receiver-a").unwrap();
    for _ in 0..1_000 {
        driver.publisher.offer(&recipient, 7);
    }
    driver.silent(Duration::from_millis(350)).await;
    driver.stop().await;
}

#[tokio::test]
#[ignore = "requires an isolated Valkey server"]
async fn real_valkey_carries_only_scoped_bounded_discovery_and_recovers() {
    let endpoint = std::env::var("CMA_TEST_VALKEY_URL").expect("disposable Valkey endpoint");
    let mut control = redis::Client::open(endpoint.as_str())
        .unwrap()
        .get_multiplexed_async_connection()
        .await
        .unwrap();
    let recipient = AddressPart::parse("receiver-a").unwrap();
    let other_recipient = AddressPart::parse("receiver-b").unwrap();
    let topic = "wake:v1:trial.1:receiver-a";

    // Pub/Sub can drop a valid hint when the recipient is absent.
    assert_eq!(publish(&mut control, topic, &[1, 1, 0, 32]).await, 0);
    let mut driver = Driver::start(&endpoint, "trial.1");
    assert_eq!(driver.next().await, WakeEvent::Subscribed);

    let sender_recipient = AddressPart::parse("sender-a").unwrap();
    let (publisher, sender_driver) = WakeConfig::parse(&endpoint, "trial.1")
        .unwrap()
        .wake_pair(sender_recipient, 1024);
    publisher.offer(&recipient, 31);
    sleep(Duration::from_millis(120)).await;
    let mut sender = Driver::spawn(publisher, sender_driver);
    assert_eq!(sender.next().await, WakeEvent::Subscribed);
    driver.silent(Duration::from_millis(20)).await;
    sender.publisher.offer(&recipient, 33);
    assert_eq!(driver.next().await, WakeEvent::Discovery(33));
    sender.stop().await;

    driver.publisher.offer(&other_recipient, 1);
    driver.publisher.offer(&recipient, 1024);
    assert_eq!(
        publish(&mut control, "wake:v1:other:receiver-a", &[1, 1, 0, 7]).await,
        0,
    );
    for packet in [
        &[2, 1, 0, 7][..],
        &[1, 2, 0, 7],
        &[1, 1, 4, 0],
        &[1, 1, 0, 7, 0],
        &[1, 1, 0],
    ] {
        assert_eq!(publish(&mut control, topic, packet).await, 1);
    }
    driver.silent(Duration::from_millis(130)).await;
    driver.publisher.offer(&recipient, 1023);
    assert_eq!(driver.next().await, WakeEvent::Discovery(1023));

    // A valid forged message carries a shard hint and no work identity.
    sleep(Duration::from_millis(110)).await;
    assert_eq!(publish(&mut control, topic, &[1, 1, 1, 2]).await, 1);
    assert_eq!(driver.next().await, WakeEvent::Discovery(258));
    for _ in 0..64 {
        driver.publisher.offer(&recipient, 258);
    }
    driver.silent(Duration::from_millis(75)).await;

    // Delay the command beyond its delivery budget, then observe recovery
    // with a new hint. The driver does not retry the timed-out command.
    redis::cmd("CLIENT")
        .arg(("PAUSE", 350, "ALL"))
        .query_async::<()>(&mut control)
        .await
        .unwrap();
    driver.publisher.offer(&recipient, 45);
    sleep(Duration::from_millis(450)).await;
    if let Ok(event) = driver.events.try_recv() {
        // The server may have accepted a command before its client timed out.
        // That single, uncertain delivery is allowed.
        assert_eq!(event, WakeEvent::Discovery(45));
    }
    assert!(driver.events.try_recv().is_err());
    driver.publisher.offer(&recipient, 46);
    assert_eq!(driver.next().await, WakeEvent::Discovery(46));

    let disconnected: u64 = redis::cmd("CLIENT")
        .arg(("KILL", "TYPE", "pubsub"))
        .query_async(&mut control)
        .await
        .unwrap();
    assert_eq!(disconnected, 1);
    assert_eq!(driver.next().await, WakeEvent::Subscribed);
    driver.publisher.offer(&recipient, 47);
    assert_eq!(driver.next().await, WakeEvent::Discovery(47));

    let shutdown = redis::cmd("SHUTDOWN")
        .arg("NOSAVE")
        .query_async::<()>(&mut control)
        .await;
    assert!(shutdown.is_err(), "Valkey must close the connection");
    driver.publisher.offer(&recipient, 48);
    driver.silent(Duration::from_millis(400)).await;
    assert_eq!(driver.next().await, WakeEvent::Subscribed);

    // A publisher may also hold a closed pre-restart connection. A new hint
    // after one backoff window can travel without replaying the dropped hint.
    driver.publisher.offer(&recipient, 49);
    match timeout(Duration::from_millis(320), driver.events.recv()).await {
        Ok(event) => assert_eq!(event, Some(WakeEvent::Discovery(49))),
        Err(_) => {
            driver.publisher.offer(&recipient, 50);
            assert_eq!(driver.next().await, WakeEvent::Discovery(50));
        }
    }
    driver.stop().await;
}

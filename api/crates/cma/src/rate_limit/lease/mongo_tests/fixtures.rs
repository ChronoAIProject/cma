use super::*;
use mongodb::{
    event::{command::CommandEvent, EventHandler},
    options::ClientOptions,
    Client,
};

pub(super) struct Fixture {
    pub database: mongodb::Database,
    pub store: Arc<MongoRequestLimits>,
    pub commands: Arc<Mutex<Vec<Document>>>,
}

impl Fixture {
    pub async fn new() -> Self {
        let uri =
            std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set required");
        let mut options = ClientOptions::parse(uri).await.unwrap();
        let commands = Arc::new(Mutex::new(Vec::new()));
        let captured = commands.clone();
        options.command_event_handler = Some(EventHandler::callback(move |event| {
            if let CommandEvent::Started(event) = event {
                if ["findAndModify", "aggregate", "insert"]
                    .iter()
                    .any(|name| event.command.get_str(name).ok() == Some(COLLECTION))
                {
                    captured.lock().unwrap().push(event.command);
                }
            }
        }));
        let database = Client::with_options(options).unwrap().database(&format!(
            "cma_default_lease_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let store = Arc::new(MongoRequestLimits::open(&database).await.unwrap());
        Self {
            database,
            store,
            commands,
        }
    }

    pub fn take_commands(&self) -> Vec<Document> {
        std::mem::take(&mut *self.commands.lock().unwrap())
    }
}

pub(super) fn normalized(mut commands: Vec<Document>) -> Vec<Document> {
    for command in &mut commands {
        for field in ["lsid", "txnNumber", "$clusterTime", "$db"] {
            command.remove(field);
        }
        if let Some(mongodb::bson::Bson::Array(documents)) = command.get_mut("documents") {
            for document in documents {
                if let mongodb::bson::Bson::Document(document) = document {
                    document.insert("expires_at", mongodb::bson::DateTime::from_millis(0));
                }
            }
        }
    }
    commands
}

pub(super) fn config(enabled: bool) -> crate::config::RateLimitConfig {
    let n = |value| std::num::NonZeroU32::new(value).unwrap();
    crate::config::RateLimitConfig {
        admission_per_minute: n(6000),
        health_per_minute: n(120),
        default_per_minute: n(600),
        create_per_minute: n(10),
        input_per_minute: n(120),
        control_per_minute: n(120),
        control_tier_enabled: true,
        response_input_tier_enabled: true,
        anonymous_public: crate::config::AnonymousPublicConfig {
            enabled: false,
            per_minute: n(1200),
            concurrency: n(16),
        },
        default_lease_enabled: enabled,
    }
}

pub(super) struct UnavailableCharge;

#[async_trait::async_trait]
impl Charge for UnavailableCharge {
    type Error = ();

    async fn charge(&self, _: &str, _: u32, _: u32) -> Result<Option<u64>, Self::Error> {
        Err(())
    }
}

pub(super) async fn record_arrivals(table: &LeaseTable, key: &str, limit: u32, count: u32) {
    // Record actual arrivals without leaving prepaid credits or touching MongoDB.
    for _ in 0..count {
        assert_eq!(
            table.check(&UnavailableCharge, key, limit).await,
            Err(Refusal::Unavailable)
        );
    }
}

pub(super) async fn finish_lease_window() {
    tokio::time::advance(std::time::Duration::from_secs(90)).await;
    tokio::time::resume();
}

pub(super) async fn assert_empty_lease_table(table: &LeaseTable) {
    use std::future::{poll_fn, Future};

    const CAPACITY: usize = 16_384;
    struct ExpectedCharge {
        tokens: u32,
        calls: AtomicU32,
    }

    #[async_trait::async_trait]
    impl Charge for ExpectedCharge {
        type Error = ();

        async fn charge(
            &self,
            _: &str,
            limit: u32,
            tokens: u32,
        ) -> Result<Option<u64>, Self::Error> {
            assert_eq!((limit, tokens), (600, self.tokens));
            self.calls.fetch_add(1, Ordering::Relaxed);
            Ok(None)
        }
    }

    let cached = ExpectedCharge {
        tokens: 3,
        calls: AtomicU32::new(0),
    };
    let direct = ExpectedCharge {
        tokens: 1,
        calls: AtomicU32::new(0),
    };
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();

    // A fresh table caches a three-credit charge for every available entry.
    // The first key past capacity uses a single direct charge.
    tokio::time::pause();
    let probes = async {
        for index in 0..CAPACITY {
            let key = format!("fixture-empty-probe-{index}");
            table.check(&cached, &key, 600).await.unwrap();
        }
        table
            .check(&direct, "fixture-empty-overflow", 600)
            .await
            .unwrap();
    };
    tokio::pin!(probes);
    poll_fn(|cx| metrics::with_local_recorder(&recorder, || probes.as_mut().poll(cx))).await;
    tokio::time::resume();

    assert_eq!(cached.calls.load(Ordering::Relaxed), CAPACITY as u32);
    assert_eq!(direct.calls.load(Ordering::Relaxed), 1);
    // Cleanup of a previously occupied expired slot would also fail emptiness.
    assert!(!handle
        .render()
        .contains("cma_rate_default_lease_discarded_total"));
}

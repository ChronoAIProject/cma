use super::*;
use mongodb::{
    error::{ErrorKind, WriteFailure},
    event::{cmap::CmapEvent, sdam::SdamEvent},
};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Default)]
pub(super) struct Stats {
    pub commands: BTreeMap<String, usize>,
    pub bytes: usize,
    pub documents: usize,
    pub failed: usize,
    pub checkouts: usize,
    pub checkout_failed: usize,
    pub command_us: BTreeMap<String, u128>,
    pub checkout_us: u128,
    pub connections_ready: usize,
    pub peak_in_use: usize,
    pub hold_us: u128,
    pub checkout_p95_us: u128,
}
impl Stats {
    pub fn count(&self) -> usize {
        self.commands.values().sum()
    }
}
#[derive(Default)]
pub(super) struct Meter {
    stats: Mutex<Stats>,
    replies: Mutex<Vec<Document>>,
    pending: Mutex<BTreeMap<i32, String>>,
    holds: Mutex<BTreeMap<u32, Instant>>,
    waits: Mutex<Vec<u128>>,
}
impl Meter {
    pub fn take(&self) -> Stats {
        let mut stats = std::mem::take(&mut *self.stats.lock().unwrap());
        let mut waits = std::mem::take(&mut *self.waits.lock().unwrap());
        waits.sort_unstable();
        if !waits.is_empty() {
            stats.checkout_p95_us = waits[(waits.len() * 95).div_ceil(100) - 1];
        }
        // Byte accounting is exact, but serializing reply copies is measurement
        // work, not request work. Do it after the measured requests have settled.
        for reply in std::mem::take(&mut *self.replies.lock().unwrap()) {
            stats.bytes += reply.to_vec().unwrap().len();
        }
        stats
    }
    pub async fn client(self: &Arc<Self>, app: &str) -> Client {
        self.client_with_command_observer(app, true).await
    }

    pub async fn client_without_command_observer(self: &Arc<Self>, app: &str) -> Client {
        self.client_with_command_observer(app, false).await
    }

    async fn client_with_command_observer(
        self: &Arc<Self>,
        app: &str,
        observe_commands: bool,
    ) -> Client {
        let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
            .await
            .unwrap();
        options.app_name = Some(app.into());
        options.max_pool_size = Some(
            std::env::var("CMA_LIST_TEST_POOL_SIZE")
                .ok()
                .map(|v| v.parse().unwrap())
                .unwrap_or(100),
        );
        let started = Instant::now();
        if observe_commands {
            let meter = self.clone();
            let app = app.to_owned();
            options.command_event_handler =
                Some(EventHandler::callback(move |event| match event {
                    CommandEvent::Started(event) => {
                        let collection = event
                            .command
                            .get_str(if event.command_name == "getMore" {
                                "collection"
                            } else {
                                &event.command_name
                            })
                            .unwrap_or("none");
                        meter.pending.lock().unwrap().insert(
                            event.request_id,
                            format!(
                                "{collection}/{}/{}",
                                event.command_name,
                                event.command.get_str("comment").unwrap_or("none")
                            ),
                        );
                        *meter
                            .stats
                            .lock()
                            .unwrap()
                            .commands
                            .entry(format!("{collection}/{}", event.command_name))
                            .or_default() += 1;
                    }
                    CommandEvent::Succeeded(event) => {
                        let mut stats = meter.stats.lock().unwrap();
                        *stats
                            .command_us
                            .entry(
                                meter
                                    .pending
                                    .lock()
                                    .unwrap()
                                    .remove(&event.request_id)
                                    .unwrap(),
                            )
                            .or_default() += event.duration.as_micros();
                        if let Ok(cursor) = event.reply.get_document("cursor") {
                            stats.documents += cursor
                                .get_array("firstBatch")
                                .or_else(|_| cursor.get_array("nextBatch"))
                                .unwrap()
                                .len();
                        }
                        drop(stats);
                        meter.replies.lock().unwrap().push(event.reply);
                    }
                    CommandEvent::Failed(event) => {
                        meter.pending.lock().unwrap().remove(&event.request_id);
                        meter.stats.lock().unwrap().failed += 1;
                        log_failure(
                            "LIST_DRIVER_FAILURE",
                            &app,
                            started,
                            &event.command_name,
                            event.duration,
                            &event.failure.kind,
                        );
                    }
                    _ => {}
                }));
        } else {
            crate::store::mongo_latency::observe(&mut options);
        }
        let heartbeat_app = app.to_owned();
        options.sdam_event_handler = Some(EventHandler::callback(move |event| {
            if let SdamEvent::ServerHeartbeatFailed(event) = event {
                log_failure(
                    "LIST_HEARTBEAT_FAILURE",
                    &heartbeat_app,
                    started,
                    "hello",
                    event.duration,
                    &event.failure.kind,
                );
            }
        }));

        let meter = self.clone();
        let app = app.to_owned();
        options.cmap_event_handler = Some(EventHandler::callback(move |event| {
            if let CmapEvent::PoolCleared(event) = &event {
                eprintln!(
                    "LIST_POOL_CLEARED app={app} elapsed_us={} interrupt_in_use={}",
                    started.elapsed().as_micros(),
                    event.interrupt_in_use_connections
                );
            }
            let mut stats = meter.stats.lock().unwrap();
            match event {
                CmapEvent::ConnectionCheckedOut(event) => {
                    stats.checkouts += 1;
                    stats.checkout_us += event.duration.as_micros();
                    meter.waits.lock().unwrap().push(event.duration.as_micros());
                    let mut holds = meter.holds.lock().unwrap();
                    assert!(holds.insert(event.connection_id, Instant::now()).is_none());
                    stats.peak_in_use = stats.peak_in_use.max(holds.len());
                }
                CmapEvent::ConnectionCheckedIn(event) => {
                    if let Some(start) = meter.holds.lock().unwrap().remove(&event.connection_id) {
                        stats.hold_us += start.elapsed().as_micros();
                    }
                }
                CmapEvent::ConnectionClosed(event) => {
                    meter.holds.lock().unwrap().remove(&event.connection_id);
                }
                CmapEvent::ConnectionReady(_) => stats.connections_ready += 1,
                CmapEvent::ConnectionCheckoutFailed(_) => stats.checkout_failed += 1,
                _ => {}
            }
        }));
        Client::with_options(options).unwrap()
    }
}

fn log_failure(
    event: &str,
    app: &str,
    started: Instant,
    command: &str,
    duration: Duration,
    error: &ErrorKind,
) {
    // Log classifications only. Driver error messages can contain connection
    // addresses or details from the request or response.
    let (kind, code, io_kind) = match error {
        ErrorKind::Command(error) => ("command", Some(error.code), None),
        ErrorKind::ConnectionPoolCleared { .. } => ("connection_pool_cleared", None, None),
        ErrorKind::Io(error) => ("io", None, Some(error.kind())),
        ErrorKind::ServerSelection { .. } => ("server_selection", None, None),
        ErrorKind::DnsResolve { .. } => ("dns_resolution", None, None),
        ErrorKind::Authentication { .. } => ("authentication", None, None),
        ErrorKind::InvalidArgument { .. } => ("invalid_argument", None, None),
        ErrorKind::InvalidResponse { .. } => ("invalid_response", None, None),
        ErrorKind::InvalidTlsConfig { .. } => ("invalid_tls_config", None, None),
        ErrorKind::Bson(_) => ("bson", None, None),
        ErrorKind::BsonDeserialization(_) => ("bson_deserialization", None, None),
        ErrorKind::BsonSerialization(_) => ("bson_serialization", None, None),
        ErrorKind::Internal { .. } => ("internal", None, None),
        ErrorKind::Transaction { .. } => ("transaction", None, None),
        ErrorKind::SessionsNotSupported => ("sessions_not_supported", None, None),
        ErrorKind::IncompatibleServer { .. } => ("incompatible_server", None, None),
        ErrorKind::Shutdown => ("shutdown", None, None),
        ErrorKind::Write(WriteFailure::WriteError(error)) => ("write", Some(error.code), None),
        ErrorKind::Write(WriteFailure::WriteConcernError(error)) => {
            ("write_concern", Some(error.code), None)
        }
        ErrorKind::InsertMany(_) => ("insert_many", None, None),
        ErrorKind::BulkWrite(_) => ("bulk_write", None, None),
        ErrorKind::GridFs(_) => ("grid_fs", None, None),
        ErrorKind::MissingResumeToken => ("missing_resume_token", None, None),
        ErrorKind::Custom(_) => ("custom", None, None),
        _ => ("other", None, None),
    };
    eprintln!(
        "{event} app={app} elapsed_us={} command={command} duration_us={} kind={kind} code={code:?} io_kind={io_kind:?}",
        started.elapsed().as_micros(),
        duration.as_micros()
    );
}

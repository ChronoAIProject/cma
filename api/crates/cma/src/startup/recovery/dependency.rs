//! Coalesce connectivity loss into the existing readiness monitor.
use mongodb::{
    bson::{doc, Document},
    error::{Error, ErrorKind},
    event::{sdam::SdamEvent, EventHandler},
    options::{ClientOptions, ReadConcern, ReadPreference},
    Database,
};
use std::{
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use tokio::{sync::Notify, time::Instant};

#[derive(Clone, Default)]
pub(crate) struct Dependency(Arc<State>);

struct State {
    observation: Mutex<Observation>,
    probe: Notify,
    database: Option<mongodb::Database>,
    initial_check: Option<crate::health::CompletedCheck>,
    fatal: tokio::sync::watch::Sender<bool>,
}

#[derive(Default)]
struct Observation {
    checked: Option<Instant>,
    lost: Option<Instant>,
    startup_io_failure: bool,
    manager: Weak<crate::agent_manager::AgentManager>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            observation: Mutex::default(),
            probe: Notify::new(),
            database: None,
            initial_check: None,
            fatal: tokio::sync::watch::channel(false).0,
        }
    }
}

tokio::task_local! {
    pub(crate) static OBSERVE: Dependency;
    pub(super) static SERVING: Dependency;
}

impl Dependency {
    pub(super) fn with_database(
        database: Database,
        initial_check: crate::health::CompletedCheck,
    ) -> Self {
        let started = initial_check.started;
        Self(Arc::new(State {
            database: Some(database),
            initial_check: Some(initial_check),
            observation: Mutex::new(Observation {
                checked: Some(started),
                ..Observation::default()
            }),
            ..State::default()
        }))
    }

    pub(crate) fn initial_check(&self) -> Option<crate::health::CompletedCheck> {
        self.0.initial_check.clone()
    }

    pub(crate) fn readiness_database() -> Option<mongodb::Database> {
        OBSERVE
            .try_with(|dependency| dependency.0.database.clone())
            .ok()
            .flatten()
    }

    pub(crate) fn current() -> Option<Self> {
        OBSERVE.try_with(Clone::clone).ok()
    }

    pub(crate) fn attach(options: &mut ClientOptions) {
        let Some(dependency) = Self::current() else {
            return;
        };
        options.sdam_event_handler = Some(EventHandler::callback(move |event| {
            if let SdamEvent::TopologyDescriptionChanged(event) = event {
                if event.new_description.compatibility_error().is_some() {
                    dependency.incompatible();
                } else if event.previous_description.has_writable_server()
                    && !event.new_description.has_writable_server()
                {
                    dependency.connectivity_lost();
                }
            }
        }));
    }

    pub(super) fn track(&self, manager: &Arc<crate::agent_manager::AgentManager>) {
        let mut observation = self.0.observation.lock().unwrap();
        observation.manager = Arc::downgrade(manager);
        if observation.lost.is_some() {
            manager.coordinator.hold_new_ownership(true);
        }
    }

    pub(crate) fn connectivity_lost(&self) {
        let mut observation = self.0.observation.lock().unwrap();
        observation.lost = Some(Instant::now());
        if let Some(manager) = observation.manager.upgrade() {
            manager.coordinator.hold_new_ownership(true);
        }
        self.0.probe.notify_one();
    }

    fn probe_failed(&self) {
        let mut observation = self.0.observation.lock().unwrap();
        if observation
            .lost
            .is_none_or(|lost| observation.checked.is_some_and(|checked| checked >= lost))
        {
            observation.lost = Some(Instant::now());
            if let Some(manager) = observation.manager.upgrade() {
                manager.coordinator.hold_new_ownership(true);
            }
        }
    }

    pub(crate) fn checked(&self, started: Instant, success: bool) {
        if success {
            self.0.observation.lock().unwrap().checked = Some(started);
            self.refresh_ownership_gate();
        } else {
            self.probe_failed();
        }
    }

    pub(crate) async fn probe_requested(&self) {
        self.0.probe.notified().await;
    }

    pub(super) fn available(&self) -> bool {
        let observation = self.0.observation.lock().unwrap();
        !self.has_failed() && observation.available()
    }

    pub(crate) fn refresh_ownership_gate(&self) {
        let mut observation = self.0.observation.lock().unwrap();
        let available = !*self.0.fatal.borrow() && observation.available();
        if let Some(manager) = observation.manager.upgrade() {
            manager.coordinator.hold_new_ownership(!available);
        }
        if available {
            observation.lost = None;
        }
    }

    pub(crate) fn incompatible(&self) {
        self.0.fatal.send_replace(true);
        self.connectivity_lost();
    }

    pub(super) async fn failed(&self) {
        crate::shutdown::signalled(self.0.fatal.subscribe()).await;
    }

    pub(super) fn has_failed(&self) -> bool {
        *self.0.fatal.borrow()
    }

    pub(super) fn lost_since(&self) -> Option<Instant> {
        self.0.observation.lock().unwrap().lost
    }

    pub(super) fn startup_failed_temporarily(&self) -> bool {
        let state = self.0.observation.lock().unwrap();
        state.startup_io_failure && !*self.0.fatal.borrow()
    }
}

pub(super) async fn verify_lifecycle_schema(db: &Database) -> Result<(), String> {
    use cma_service_migrations::{atomic_lifecycle as migration, indexes, inspect};

    let manifest = migration::manifest(db).await?;
    let ledger = db.collection::<Document>(migration::LEDGER);
    let common = doc! {
        "schema": 1,
        "service": migration::SERVICE,
        "migration": migration::MIGRATION_ID,
        "checksum": manifest.checksum(),
    };
    let read_receipt = |id: &str| {
        ledger
            .find_one(doc! {"_id": id})
            .selection_criteria(ReadPreference::Primary.into())
            .read_concern(ReadConcern::majority())
            .max_time(Duration::from_secs(2))
    };
    let completion_id = format!("completed:{}", migration::MIGRATION_ID);
    let complete = read_receipt(&completion_id)
        .await
        .map_err(|error| startup_read_error(&error))?
        .ok_or("Lifecycle migration completion is missing")?;
    let mut completion_identity = common.clone();
    completion_identity.extend(doc! {"_id": completion_id, "kind": "completion"});
    let attempt = complete
        .get_str("attempt")
        .map_err(|_| "Invalid migration attempt")?;
    let fence = complete
        .get_i64("fence")
        .map_err(|_| "Invalid migration fence")?;
    if attempt.is_empty() || fence <= 0 || !receipt_matches(&complete, &completion_identity) {
        return Err("Invalid lifecycle migration completion".into());
    }
    let attempt_receipt = read_receipt(attempt)
        .await
        .map_err(|error| startup_read_error(&error))?
        .ok_or("Lifecycle migration attempt receipt is missing")?;
    let mut attempt_identity = common;
    attempt_identity
        .extend(doc! {"_id": attempt, "kind": "attempt", "outcome": "completed", "fence": fence});
    if !receipt_matches(&attempt_receipt, &attempt_identity) {
        return Err("Invalid lifecycle migration attempt receipt".into());
    }

    let indexes_ready = inspect(async {
        indexes(
            db,
            migration::OUTBOX_DEBTS,
            migration::outbox_debt_indexes(),
        )
        .await
        .map_err(|error| startup_read_error(&error))?;
        indexes(db, "agent_log", vec![migration::agent_log_sequence_index()])
            .await
            .map_err(|error| startup_read_error(&error))
    })
    .await?;
    if !indexes_ready {
        return Err("Required lifecycle indexes are missing".into());
    }
    Ok(())
}

fn receipt_matches(receipt: &Document, expected: &Document) -> bool {
    expected
        .iter()
        .all(|(key, value)| receipt.get(key) == Some(value))
}

fn startup_read_error(error: &Error) -> &'static str {
    Dependency::observe_bounded_startup_io(error, false);
    "Lifecycle migration or index verification failed"
}

impl Dependency {
    pub(crate) fn observe_bounded_startup_io(error: &Error, ambiguous_write: bool) -> bool {
        let retryable = temporary(error)
            || matches!(error.kind.as_ref(), ErrorKind::Command(command) if command.code == 50)
            || ambiguous_write
                && (error.contains_label("RetryableWriteError")
                    || matches!(
                        error.kind.as_ref(),
                        ErrorKind::Write(mongodb::error::WriteFailure::WriteConcernError(_))
                    ));
        Self::record_startup_io(retryable);
        retryable
    }

    pub(crate) fn record_startup_io(retryable: bool) {
        if let Some(dependency) = Self::current() {
            dependency.0.observation.lock().unwrap().startup_io_failure = retryable;
        }
    }
}

impl Observation {
    fn available(&self) -> bool {
        self.checked.is_some_and(|checked| {
            checked.elapsed() < Duration::from_secs(5)
                && self.lost.is_none_or(|lost| {
                    checked >= lost
                        && self
                            .manager
                            .upgrade()
                            .is_none_or(|manager| manager.confirmed_since(lost))
                })
        })
    }
}

/// Record a typed driver failure at an error boundary before public store
/// errors erase the driver's kind. The scope exists only during startup.
pub(crate) fn observe_mongo_startup_error(error: &Error) {
    if let Some(dependency) = Dependency::current() {
        dependency.0.observation.lock().unwrap().startup_io_failure = temporary(error);
    }
}

pub(crate) fn observe_mongo_request_error(error: &Error) {
    let _ = SERVING.try_with(|dependency| {
        // A command timeout could be a slow query. Confirm through the same
        // probe before treating that case as deployment-wide unavailability.
        if matches!(error.kind.as_ref(), ErrorKind::Io(error) if error.kind() == std::io::ErrorKind::TimedOut) {
            dependency.0.probe.notify_one();
        } else if temporary(error) {
            dependency.connectivity_lost();
        }
    });
}

pub(crate) fn temporary(error: &Error) -> bool {
    match error.kind.as_ref() {
        ErrorKind::ServerSelection { .. } | ErrorKind::ConnectionPoolCleared { .. } => true,
        ErrorKind::Io(error) => matches!(
            error.kind(),
            std::io::ErrorKind::ConnectionAborted
                | std::io::ErrorKind::ConnectionRefused
                | std::io::ErrorKind::ConnectionReset
                | std::io::ErrorKind::BrokenPipe
                | std::io::ErrorKind::TimedOut
                | std::io::ErrorKind::UnexpectedEof
        ),
        // Primary changes can arrive as command errors before SDAM updates.
        ErrorKind::Command(error) => {
            matches!(error.code, 91 | 189 | 10107 | 11600 | 11602 | 13435 | 13436)
        }
        _ => false,
    }
}

#[cfg(test)]
pub(super) mod profile {
    use super::*;
    use futures_util::TryStreamExt as _;
    use mongodb::bson::{Bson, DateTime};

    pub(in crate::startup::recovery) const APP: &str = "e1-startup";
    const HISTORY: &[&str] = &[
        "sandboxes",
        "workspaces",
        "worktrees",
        "agents",
        "agent_commands",
        "outbox_debts",
        "runtime_backend_routes",
    ];

    pub(in crate::startup::recovery) async fn clock(db: &Database) -> DateTime {
        *db.run_command(doc! {"hello":1})
            .await
            .unwrap()
            .get_datetime("localTime")
            .unwrap()
    }

    async fn commands(db: &Database, interval: Document) -> Vec<Document> {
        db.collection("system.profile")
            .find(doc! {"appName": APP, "ts": interval, "$or":[
                {"command.find": {"$in": HISTORY}},
                {"command.aggregate": {"$in": HISTORY}},
                {"command.count": {"$in": HISTORY}},
                {"command.getMore": {"$exists": true}, "$or": [
                    {"command.collection": {"$in": HISTORY}},
                    {"originatingCommand.find": {"$in": HISTORY}},
                    {"originatingCommand.aggregate": {"$in": HISTORY}},
                ]},
            ]})
            .sort(doc! {"$natural":1})
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap()
    }

    pub(in crate::startup::recovery) async fn assert_no_startup_ddl(
        db: &Database,
        launched: DateTime,
        first_response: DateTime,
    ) {
        let unexpected = db
            .collection::<Document>("system.profile")
            .find_one(doc! {
                "appName": APP, "ts": {"$gte": launched, "$lte": first_response},
                "$or": [
                    {"command.create": {"$exists": true}},
                    {"command.createIndexes": {"$exists": true}},
                    {"command.collMod": {"$exists": true}},
                    {"command.dropIndexes": {"$exists": true}},
                    {"command.drop": {"$exists": true}},
                    {"command.renameCollection": {"$exists": true}},
                ],
            })
            .await
            .unwrap();
        assert!(
            unexpected.is_none(),
            "runtime issued MongoDB DDL before readiness: {unexpected:?}"
        );
    }

    pub(in crate::startup::recovery) async fn assert_no_historical_scan(
        db: &Database,
        launched: DateTime,
        first_response: DateTime,
    ) {
        let receipt = db
            .collection::<Document>("system.profile")
            .find_one(doc! {
                "appName": APP, "ts": {"$gte": launched, "$lte": first_response},
                "command.find": cma_service_migrations::atomic_lifecycle::LEDGER,
                "command.filter._id": format!("completed:{}", cma_service_migrations::atomic_lifecycle::MIGRATION_ID),
                "nreturned": 1,
            })
            .await
            .unwrap();
        assert!(
            receipt.is_some(),
            "Mongo profiling must observe the candidate's readiness receipt read"
        );
        let evidence = commands(db, doc! {"$gte":launched, "$lte":first_response}).await;
        assert!(
            !has_historical_scan(&evidence),
            "Mongo command profile shows a historical scan before the readiness response"
        );
    }

    fn has_historical_scan(evidence: &[Document]) -> bool {
        let mut examined = 0;
        evidence.iter().any(|entry| {
            let full_scan = entry
                .get_str("planSummary")
                .is_ok_and(|plan| plan.contains("COLLSCAN"));
            examined += number(entry.get("docsExamined"))
                .max(number(entry.get("keysExamined")))
                .max(1);
            full_scan || examined >= 1_000
        })
    }

    fn number(value: Option<&Bson>) -> i64 {
        match value {
            Some(Bson::Int32(number)) => i64::from(*number),
            Some(Bson::Int64(number)) => *number,
            _ => 0,
        }
    }

    pub(in crate::startup::recovery) async fn authority_read_after(
        db: &Database,
        since: DateTime,
    ) -> bool {
        commands(db, doc! {"$gt":since}).await.iter().any(|entry| {
            let Ok(command) = entry.get_document("command") else {
                return false;
            };
            let Ok(filter) = command.get_document("filter") else {
                return false;
            };
            command.get_str("find").ok() == Some("sandboxes")
                && command
                    .get_document("sort")
                    .ok()
                    .is_some_and(|sort| sort.get_i32("_id").ok() == Some(1))
                && filter
                    .get_document("retained_sandbox_quarantine")
                    .and_then(|predicate| predicate.get_bool("$exists"))
                    .ok()
                    == Some(false)
                && filter.keys().all(|key| {
                    key == "retained_sandbox_quarantine"
                        || (key == "_id"
                            && filter
                                .get_document(key)
                                .is_ok_and(|id| id.contains_key("$gt")))
                })
                && number(entry.get("nreturned")) > 0
        })
    }

    #[test]
    fn historical_scan_accumulates_documents_across_cursor_continuations() {
        let mut evidence = vec![
            doc! {"command":{"aggregate":"sandboxes"}, "cursorid":7_i64, "docsExamined":400},
            doc! {"command":{"getMore":7_i64, "collection":"sandboxes"}, "docsExamined":400},
            doc! {"command":{"getMore":11_i64, "collection":"sandboxes"}, "docsExamined":100},
        ];
        assert!(!has_historical_scan(&evidence));
        evidence
            .push(doc! {"command":{"getMore":7_i64, "collection":"sandboxes"}, "keysExamined":200});
        assert!(has_historical_scan(&evidence));
        assert!(has_historical_scan(&[doc! {
            "command":{"aggregate":"sandboxes","pipeline":[{"$count":"quarantined"}]},
            "keysExamined":50_000,
        }]));
    }

    #[test]
    fn historical_scan_accumulates_completed_pages_and_route_lookups() {
        let mut evidence =
            vec![doc! {"command":{"find":"sandboxes", "limit":50}, "docsExamined":50}; 18];
        let route = doc! {"command":{"find":"runtime_backend_routes", "limit":1}, "keysExamined":1};
        assert!(HISTORY.contains(&"runtime_backend_routes"));
        assert!(!has_historical_scan(&evidence));
        evidence.extend(std::iter::repeat_n(route, 100));
        assert!(has_historical_scan(&evidence));
    }
}

//! Consumed BSON accounting at selected store read boundaries, not wire traffic.
use cma_kit_mongo::read_consumption::{
    advance_and_measure, advance_session_and_measure, ReadConsumption,
};
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc, LazyLock,
};

// Reuse the static schema inventory. Never retain an unknown collection name.
const COLLECTIONS: &[&str] = super::isolation::COLLECTIONS;
#[derive(Default)]
struct Totals {
    operations: AtomicU64,
    failures: AtomicU64,
    documents: AtomicU64,
    bytes: AtomicU64,
    changed: AtomicBool,
}
struct Counters([Totals; COLLECTIONS.len() + 1]);
impl Default for Counters {
    fn default() -> Self {
        Self(std::array::from_fn(|_| Totals::default()))
    }
}
static COUNTERS: LazyLock<Arc<Counters>> = LazyLock::new(Arc::default);
fn class(collection: &str) -> usize {
    COLLECTIONS
        .iter()
        .position(|name| *name == collection)
        .unwrap_or(COLLECTIONS.len())
}
fn counters() -> Arc<Counters> {
    #[cfg(test)]
    if let Ok(counters) = TEST_COUNTERS.try_with(Arc::clone) {
        return counters;
    }
    Arc::clone(&COUNTERS)
}

/// One measured find traversal, including store validation. Drop preserves
/// partial consumption on query/decode/domain failure or cancellation.
/// getMore documents belong to this find; this is not a command/batch counter.
pub(super) struct Read {
    counters: Arc<Counters>,
    class: usize,
    consumption: ReadConsumption,
}
impl Read {
    pub(super) fn find(collection: &str) -> Self {
        Self {
            counters: counters(),
            class: class(collection),
            consumption: ReadConsumption::default(),
        }
    }
    pub(super) fn document(&mut self, encoded_bytes: usize) {
        let _ = DOCUMENT_OBSERVER.try_with(|observer| {
            if observer.class == self.class {
                observer.documents.fetch_add(1, Ordering::Relaxed);
            }
        });
        self.consumption.document(encoded_bytes as u64);
    }
    /// Use the supported raw cursor view, then perform the same single decode
    /// as TryStreamExt::try_next. Count before decoding so malformed rows count.
    pub(super) async fn next<T: serde::de::DeserializeOwned>(
        &mut self,
        cursor: &mut mongodb::Cursor<T>,
    ) -> mongodb::error::Result<Option<T>> {
        let Some(encoded_bytes) = advance_and_measure(cursor).await? else {
            return Ok(None);
        };
        self.document(encoded_bytes);
        tracing::debug_span!(target: "cma.agent_inventory", "bson_decode")
            .in_scope(|| cursor.deserialize_current())
            .map(Some)
    }
    pub(super) async fn next_in_session<T: serde::de::DeserializeOwned>(
        &mut self,
        cursor: &mut mongodb::SessionCursor<T>,
        session: &mut mongodb::ClientSession,
    ) -> mongodb::error::Result<Option<T>> {
        let Some(encoded_bytes) = advance_session_and_measure(cursor, session).await? else {
            return Ok(None);
        };
        self.document(encoded_bytes);
        tracing::debug_span!(target: "cma.agent_inventory", "bson_decode")
            .in_scope(|| cursor.deserialize_current())
            .map(Some)
    }
    pub(super) fn complete(&mut self) {
        self.consumption.complete();
    }
}
impl Drop for Read {
    fn drop(&mut self) {
        let totals = &self.counters.0[self.class];
        let deltas = self.consumption.deltas();
        add(&totals.operations, deltas.operations);
        add(&totals.failures, deltas.failures);
        add(&totals.documents, deltas.documents);
        add(&totals.bytes, deltas.bytes);
        totals.changed.store(true, Ordering::Release);
    }
}
fn add(counter: &AtomicU64, delta: u64) {
    if delta != 0 {
        let _ = counter.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
            Some(v.saturating_add(delta))
        });
    }
}
pub(crate) fn emit() {
    counters().emit();
}
impl Counters {
    fn emit(&self) {
        for (class, totals) in self.0.iter().enumerate() {
            if !totals.changed.swap(false, Ordering::Acquire) {
                continue;
            }
            let collection = COLLECTIONS.get(class).copied().unwrap_or("other");
            for (metric, counter) in [
                ("cma_mongo_read_operations_total", &totals.operations),
                ("cma_mongo_read_failures_total", &totals.failures),
                ("cma_mongo_read_documents_total", &totals.documents),
                ("cma_mongo_read_document_bytes_total", &totals.bytes),
            ] {
                metrics::counter!(metric, "collection" => collection, "operation" => "find")
                    .absolute(counter.load(Ordering::Relaxed));
                tracing::info!(parent: None, metric, collection, operation = "find",
                    value = counter.load(Ordering::Relaxed), "Mongo consumed read counter");
            }
        }
    }
}

#[cfg(test)]
tokio::task_local! { static TEST_COUNTERS: Arc<Counters>; }
#[cfg(test)]
pub(in crate::store) async fn isolated_test<F: std::future::Future>(future: F) -> F::Output {
    TEST_COUNTERS.scope(Arc::default(), future).await
}
#[cfg(test)]
pub(in crate::store) fn snapshot(collection: &str) -> [u64; 4] {
    let counters = counters();
    let totals = &counters.0[class(collection)];
    [
        &totals.operations,
        &totals.failures,
        &totals.documents,
        &totals.bytes,
    ]
    .map(|value| value.load(Ordering::Relaxed))
}
#[cfg(test)]
#[path = "mongo_read_telemetry_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "mongo_read_cursor_tests.rs"]
mod cursor_tests;

/// Invocation-local consumption, including malformed rows and cancellation.
/// Nested scopes replace rather than share the observer; no cross-task deltas.
#[derive(Clone)]
pub(super) struct DocumentObserver {
    class: usize,
    documents: Arc<AtomicU64>,
}
tokio::task_local! { static DOCUMENT_OBSERVER: DocumentObserver; }
impl DocumentObserver {
    pub(super) fn new(collection: &str) -> Self {
        Self {
            class: class(collection),
            documents: Arc::default(),
        }
    }
    pub(super) fn documents(&self) -> u64 {
        self.documents.load(Ordering::Relaxed)
    }
    pub(super) async fn scope<F: std::future::Future>(&self, work: F) -> F::Output {
        DOCUMENT_OBSERVER.scope(self.clone(), work).await
    }
}

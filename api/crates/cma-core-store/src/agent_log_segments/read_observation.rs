//! Application-supplied read accounting and index catalog inspection.

use mongodb::{bson::Document, Database};
use std::future::{Future, IntoFuture};

pub trait ReadObservation: Send {
    fn document(&mut self, encoded_bytes: usize);
    fn complete(&mut self);
}

pub trait ReadPort: Send + Sync {
    type Observation: ReadObservation;
    const SOURCE_KEY_INDEX: &'static str;

    fn find(collection: &str) -> Self::Observation;

    fn measure_segmented_point<F>(read: F) -> impl Future<Output = F::Output> + Send
    where
        F: IntoFuture + Send,
        F::IntoFuture: Send;

    fn inspect_source_key_index(
        database: &Database,
    ) -> impl Future<Output = Result<Vec<Document>, &'static str>> + Send;
}

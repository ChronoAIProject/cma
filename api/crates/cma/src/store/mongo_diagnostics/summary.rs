//! Project service metadata into shared MongoDB duration summaries.
use super::{micros, Command};
use cma_kit_mongo::diagnostics::{Completed, Group, DURATION_BOUNDS_US};
use std::{
    ops::{Deref, DerefMut},
    time::Duration,
};

pub(in crate::store) use cma_kit_mongo::diagnostics::Row;

#[derive(Default)]
pub(super) struct Summary(cma_kit_mongo::diagnostics::Summary);

impl Deref for Summary {
    type Target = cma_kit_mongo::diagnostics::Summary;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for Summary {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl Summary {
    pub(super) fn record(
        &mut self,
        command: &Command,
        metric: &'static str,
        duration: Duration,
        docs: Option<u64>,
        failed: bool,
    ) -> Option<Completed> {
        self.0.record(
            Group {
                pool: command.pool,
                route: command.context.route.clone(),
                worker: command.context.worker,
                phase: command.context.phase,
                command: command.command,
                collection: command.collection,
                metric,
            },
            command.outcome_known,
            duration,
            docs,
            failed,
        )
    }
}

pub(super) fn emit(completed: Option<Completed>) {
    if let Some(completed) = completed {
        for row in completed.into_rows() {
            super::output::send(super::output::Record::Summary(row));
        }
    }
}

pub(super) fn write(row: Row, queue_delay_us: u64) {
    let Row {
        key,
        value,
        elapsed,
        untracked,
    } = row;
    tracing::info!(target: "mongo_diagnostic_summary", parent: None,
        queue_delay_us, pool = key.pool, route = key.route.as_ref(), worker = key.worker, phase = key.phase,
        command = key.command, collection = key.collection, metric = key.metric,
        count = value.count, total_us = value.total_us, max_us = value.max_us,
        duration_bucket_bounds_us = ?DURATION_BOUNDS_US, duration_bucket_counts = ?value.duration_buckets,
        docs_returned = value.docs, docs_returned_known_count = value.docs_known, outcomes_unknown = value.outcomes_unknown, failures = value.failures,
        window_us = micros(elapsed), untracked,
        "MongoDB attributed totals");
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_fast_work_is_counted_and_request_hashes_do_not_expand_cardinality() {
        let mut summary = Summary::default();
        let mut command = super::super::metadata("find", "agents", false, false);
        for i in 0..1000 {
            command.context.request_hash = format!("{i:064x}").into();
            assert!(summary
                .record(&command, "hold", Duration::from_micros(10), None, false)
                .is_none());
        }
        let rows: Vec<_> = summary.drain().into_rows().collect();
        assert_eq!(rows.len(), 1);
        let value = &rows[0].value;
        assert_eq!(
            (value.count, value.total_us, value.max_us),
            (1000, 10_000, 10)
        );
    }

    #[test]
    fn emitted_summary_exposes_fixed_bounds_and_counts_without_private_values() {
        let output = super::super::tests::Output::default();
        let subscriber = tracing_subscriber::fmt()
            .json()
            .without_time()
            .with_current_span(false)
            .with_span_list(false)
            .with_writer(output.clone())
            .finish();
        let _guard = tracing::subscriber::set_default(subscriber);
        assert!(super::super::output::initialize());
        let mut command = super::super::metadata("find", "auth_subjects", false, false);
        command.context.request_hash = "private-request-correlation".into();
        let mut summary = Summary::default();
        summary.record(&command, "command", Duration::from_millis(25), None, true);
        emit(Some(summary.drain()));
        super::super::output::flush();
        let bytes = output.0.lock().unwrap().clone();
        let text = String::from_utf8(bytes).unwrap();
        assert!(!text.contains("private-request-correlation"));
        let event: serde_json::Value = serde_json::from_str(text.trim()).unwrap();
        let fields = &event["fields"];
        let bounds: Vec<u64> =
            serde_json::from_str(fields["duration_bucket_bounds_us"].as_str().unwrap()).unwrap();
        let counts: Vec<u64> =
            serde_json::from_str(fields["duration_bucket_counts"].as_str().unwrap()).unwrap();
        assert_eq!(bounds, DURATION_BOUNDS_US);
        assert_eq!(counts.len(), bounds.len() + 1);
        assert_eq!(counts[3], 1);
        assert_eq!(
            counts.iter().sum::<u64>(),
            fields["count"].as_u64().unwrap()
        );
        assert_eq!(fields["failures"], 1);
    }
}

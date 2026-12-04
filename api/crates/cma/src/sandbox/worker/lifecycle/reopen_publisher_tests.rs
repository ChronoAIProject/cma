use std::sync::{Arc, Mutex};

use tracing::instrument::WithSubscriber;
use tracing_subscriber::fmt::MakeWriter;

use super::*;

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<u8>>>);

impl<'a> MakeWriter<'a> for Logs {
    type Writer = <Mutex<Vec<u8>> as MakeWriter<'a>>::Writer;

    fn make_writer(&'a self) -> Self::Writer {
        self.0.as_ref().make_writer()
    }
}

#[tokio::test]
async fn publisher_reopen_reports_publication_outcomes_and_preserves_conflict() {
    for (publication, result, expected) in [
        (None, Ok(()), "ok"),
        (Some("retry_published"), Ok(()), "retry_published"),
        (Some("refusal_published"), Ok(()), "refusal_published"),
        (None, Err(SandboxStoreError::Conflict), "conflict"),
    ] {
        let logs = Logs::default();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(logs.clone())
            .finish();
        let returned = trace_reopen(async {
            assert!(reopen_diagnostics::current().is_some());
            if let Some(outcome) = publication {
                record_failure_publication(outcome);
            }
            result.clone()
        })
        .with_subscriber(subscriber)
        .await;
        assert_eq!(returned, result);
        assert!(reopen_diagnostics::current().is_none());
        let bytes = logs.0.lock().unwrap();
        let lines = std::str::from_utf8(&bytes).unwrap();
        let phase = lines
            .lines()
            .find(|line| line.contains("phase=\"publisher_reopen\""))
            .expect("publisher operation timed");
        assert!(
            phase.contains(&format!("outcome=\"{expected}\"")),
            "{phase}"
        );
    }
}

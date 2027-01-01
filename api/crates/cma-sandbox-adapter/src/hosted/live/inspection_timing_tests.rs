use std::future::{pending, ready};
use std::io;
use std::sync::{Arc, Mutex};

use super::inspection_timing::measure;
use crate::AdapterError;

struct CaptureWriter(Arc<Mutex<Vec<u8>>>);

impl io::Write for CaptureWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn native_inspection_reports_the_original_target_and_all_completion_outcomes() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&events);
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_writer(move || CaptureWriter(Arc::clone(&sink)))
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    assert_eq!(
        measure("sandbox", "success", ready(Ok(7))).await.unwrap(),
        7
    );
    let refusal = measure(
        "sandbox",
        "refused",
        ready(Err::<(), _>(AdapterError::Unavailable("fixture".into()))),
    )
    .await;
    assert!(matches!(refusal, Err(AdapterError::Unavailable(detail)) if detail == "fixture"));

    let mut unfinished = Box::pin(measure(
        "sandbox",
        "cancelled",
        pending::<crate::Result<()>>(),
    ));
    assert!(futures_util::poll!(&mut unfinished).is_pending());
    drop(unfinished);

    let logs = String::from_utf8(events.lock().unwrap().clone()).unwrap();
    let lines: Vec<_> = logs.lines().collect();
    assert_eq!(lines.len(), 3, "{logs}");
    for (line, (phase, completed, succeeded)) in lines.into_iter().zip([
        ("success", true, true),
        ("refused", true, false),
        ("cancelled", false, false),
    ]) {
        assert!(line.contains("layer3_adapter::hosted::inspection_timing"));
        assert!(line.contains("Native runtime inspection phase ended"));
        assert!(line.contains(r#"sandbox_id="sandbox""#));
        assert!(line.contains(&format!(r#"phase="{phase}""#)));
        assert!(line.contains("elapsed_ms="));
        assert!(line.contains(&format!("completed={completed}")));
        assert!(line.contains(&format!("succeeded={succeeded}")));
    }
}

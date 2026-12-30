mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test(start_paused = true)]
    async fn periodic_flush_does_not_need_another_completion_and_stops_with_client() {
        let output = super::super::tests::Output::default();
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_writer(output.clone())
            .finish();
        let _guard = tracing::subscriber::set_default(subscriber);
        let diagnostics = Diagnostics::default();
        let task = start(&diagnostics).unwrap();
        let command = super::super::metadata("find", "agents", false, false);
        diagnostics.0.lock().unwrap().summary.record(
            &command,
            "command",
            Duration::from_millis(2100),
            Some(1),
            false,
        );
        tokio::task::yield_now().await;
        tokio::time::advance(Duration::from_secs(10)).await;
        tokio::task::yield_now().await;
        super::super::output::flush();
        let logs = String::from_utf8(output.0.lock().unwrap().clone()).unwrap();
        assert!(logs.contains("MongoDB attributed totals"));
        assert!(logs.contains("total_us=2100000"));
        assert!(logs.contains("collection=\"agents\""));
        assert!(logs.contains("MongoDB diagnostic heartbeat"));
        assert!(logs.contains("tracked_commands=0"));
        drop(diagnostics);
        tokio::time::advance(Duration::from_secs(10)).await;
        task.await.unwrap();
    }
}

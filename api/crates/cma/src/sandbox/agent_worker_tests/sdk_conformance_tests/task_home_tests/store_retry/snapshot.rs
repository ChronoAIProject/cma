use super::*;

pub(super) async fn agent(harness: &Harness<MongoSandboxStore>, id: &AgentId) -> String {
    read(async {
        Ok(harness.store.get_agent(id).await?.map(|agent| {
            let lease = agent.operation_lease();
            format!(
                "status={:?} operation={:?} attempts={} {}",
                agent.status,
                lease.map(|lease| (lease.op_kind, lease.phase)),
                agent.work.attempts,
                timing(
                    &agent.work.ready_at,
                    lease.map(|lease| lease.lease_until_ms),
                    SystemTime::now()
                )
            )
        }))
    })
    .await
}

pub(super) async fn sandbox(harness: &Harness<MongoSandboxStore>, id: &SandboxId) -> String {
    read(async {
        Ok(harness.store.get_sandbox(id).await?.map(|sandbox| {
            let lease = sandbox.operation_lease();
            format!(
                "status={:?} operation={:?} attempts={} {}",
                sandbox.status,
                lease.map(|lease| (lease.op_kind, lease.phase)),
                sandbox.work.attempts,
                timing(
                    &sandbox.work.ready_at,
                    lease.map(|lease| lease.lease_until_ms),
                    SystemTime::now()
                )
            )
        }))
    })
    .await
}

pub(super) async fn read(
    future: impl std::future::Future<Output = Result<Option<String>, SandboxStoreError>>,
) -> String {
    match tokio::time::timeout(Duration::from_millis(250), future).await {
        Ok(Ok(Some(state))) => state,
        Ok(Ok(None)) => "record_missing".into(),
        Ok(Err(error)) => format!("read_error={}", super::error_class(&error)),
        Err(_) => "read_timeout".into(),
    }
}

fn timing(ready: &str, lease: Option<i64>, now: SystemTime) -> String {
    let now_ms = now
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .map(|age| age.as_millis() as i128);
    let due_in_ms = layer2_core::seconds_from_rfc3339(ready)
        .zip(now_ms)
        .map(|(seconds, now_ms)| i128::from(seconds) * 1000 - now_ms);
    let lease_in_ms = lease
        .zip(now_ms)
        .map(|(expiry, now_ms)| i128::from(expiry) - now_ms);
    format!(
        "due_in_ms={:?} lease_present={} lease_in_ms={:?}",
        due_in_ms,
        lease.is_some(),
        lease_in_ms
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timing_reports_signed_offsets_without_raw_timestamps() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_millis(10_500);
        assert_eq!(
            timing("1970-01-01T00:00:09Z", Some("1970-01-01T00:00:12Z"), now),
            "due_in_ms=Some(-1500) lease_present=true lease_in_ms=Some(1500)"
        );
        assert_eq!(
            timing("invalid", None, now),
            "due_in_ms=None lease_present=false lease_in_ms=None"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn failed_or_stalled_diagnostic_reads_do_not_mask_the_worker_error() {
        assert_eq!(read(std::future::pending()).await, "read_timeout");
        assert_eq!(
            read(async { Err(SandboxStoreError::Unavailable("private detail".into())) }).await,
            "read_error=Unavailable"
        );
        assert_eq!(read(async { Ok(None) }).await, "record_missing");
    }
}

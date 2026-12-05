use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn fleet_selection_keeps_the_title_switch_independent() {
    let mut f = Fixture::new(1_000, 6, false, 64).await;
    f.store.bounded_admission_agents.clear();
    f.store = f
        .store
        .with_fleet_log_percentage(100)
        .with_bounded_title_reads(false);
    // The title fixture is in bucket 7. Its own cap controls the legacy
    // prefix even with the shared proof fleet at 100%.
    for (enabled, title, approval, rows) in [
        (false, Some(100), Some(100), 1_001),
        (true, None, None, 201),
        (true, Some(0), Some(100), 1_001),
        (true, Some(10), Some(0), 201),
    ] {
        f.store = f
            .store
            .with_bounded_title_reads(enabled)
            .with_bounded_legacy_reader_percentages(title, approval);
        f.reset();
        reads::isolated_test(async {
            assert_eq!(
                f.store.agent_title_transcript(&f.agent.id).await.unwrap(),
                f.expected()
            );
            assert_eq!(reads::snapshot(AGENT_LOG)[2], rows, "title cap {title:?}");
        })
        .await;
        f.assert_snapshot_read_only();
    }
    f.cleanup().await;
}

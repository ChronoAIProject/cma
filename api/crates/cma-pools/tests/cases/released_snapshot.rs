use cma_pools::{select_managed_agent_release, select_released_snapshot, ReleasedRuntimeChoice};

#[test]
fn published_runtime_keeps_the_complete_snapshot_and_bootstrap_uses_both_pins() {
    let published = (
        41_u64,
        String::new(),
        None::<String>,
        (37_u64, Some(39_u64)),
    );
    assert_eq!(
        select_released_snapshot(
            Some(published.clone()),
            Some("agent-pin"),
            Some("machine-pin")
        ),
        ReleasedRuntimeChoice::Published(published),
    );
    assert_eq!(
        select_released_snapshot::<u64>(None, Some("agent-pin"), Some("machine-pin")),
        ReleasedRuntimeChoice::Bootstrap {
            agent: "agent-pin",
            machine: Some("machine-pin")
        },
    );
    assert_eq!(
        select_released_snapshot::<u64>(None, None, Some("machine-pin")),
        ReleasedRuntimeChoice::Bootstrap {
            agent: "",
            machine: Some("machine-pin")
        },
    );
    assert_eq!(
        select_released_snapshot::<u64>(None, None, None),
        ReleasedRuntimeChoice::Bootstrap {
            agent: "",
            machine: None
        },
    );
}

#[test]
fn managed_agent_release_preserves_the_difference_between_empty_and_absent() {
    assert_eq!(select_managed_agent_release(None, None), None);
    assert_eq!(
        select_managed_agent_release(None, Some("")),
        Some(String::new())
    );
    assert_eq!(
        select_managed_agent_release(None, Some("bootstrap")),
        Some("bootstrap".into())
    );
    assert_eq!(
        select_managed_agent_release(Some(String::new()), Some("bootstrap")),
        Some(String::new())
    );
    assert_eq!(
        select_managed_agent_release(Some("published".into()), Some("bootstrap")),
        Some("published".into())
    );
}

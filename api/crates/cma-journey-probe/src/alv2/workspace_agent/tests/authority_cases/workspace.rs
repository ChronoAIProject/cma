use super::*;

#[test]
fn workspace_lineage_and_offline_call_evidence_reach_assess() {
    let mut d = Diagnostic::new(
        "workspace_namesake_paused",
        CaseClass::Fault,
        "old",
        "remove",
    );
    d.subject(Replacement, "replacement", "new", "create", None);
    d.inventory("primary", M, Before, &[("workspace_ids", set(&["old"]))]);
    let marker = opaque(digest(b"marker").as_str());
    for (key, value) in [
        ("final_state", opaque("removed")),
        ("stuck_removing_count", int(0)),
        ("offline_runtime_rpc_count", int(0)),
        ("offline_revive_count", int(0)),
        ("old_directory_present_after_revive", FactValue::Bool(false)),
        ("new_directory_present_after_sweep", FactValue::Bool(true)),
        ("old_workspace_ref", opaque("old")),
        ("new_workspace_ref", opaque("new")),
        ("new_marker_sha256_before", marker.clone()),
        ("new_marker_sha256_after", marker.clone()),
    ] {
        d.fact(key, value);
    }
    d.inventory(
        "primary",
        M,
        Terminal,
        &[
            (
                "offline_tombstone_effect",
                set(&["old", "remove", "tombstone"]),
            ),
            ("tombstone_ids", set(&["tombstone"])),
        ],
    );
    d.inventory(
        "primary",
        M,
        Settled,
        &[
            ("workspace_state", opaque("removed")),
            ("workspace_ids", set(&[])),
            ("offline_revive_count", int(0)),
        ],
    );
    d.inventory("primary", M, Followup, &[("tombstone_ids", set(&[]))]);
    d.inventory(
        "primary",
        R,
        Settled,
        &[("offline_runtime_rpc_count", int(0))],
    );
    d.inventory(
        "primary",
        R,
        Followup,
        &[
            ("workspace_cleanup_lineage", set(&["old", "remove"])),
            ("live_workspace_ids", set(&[])),
        ],
    );
    d.inventory(
        "replacement",
        M,
        Settled,
        &[
            ("workspace_state", opaque("ready")),
            ("workspace_ids", set(&["new"])),
        ],
    );
    for stage in [Settled, Followup] {
        d.inventory(
            "replacement",
            R,
            stage,
            &[
                ("live_workspace_ids", set(&["new"])),
                ("marker_sha256", marker.clone()),
            ],
        );
    }
    d.inventory_event("terminal", "primary", M, Terminal);
    d.runner("delete_returned", "remove", 10_000_000);
    d.runner("replacement_dispatch", "create", 20_000_000);
    d.measure("recreate_gap", "delete_returned", "replacement_dispatch");
    d.pass();
    d.inventory(
        "primary",
        R,
        Followup,
        &[("workspace_cleanup_lineage", set(&["new", "remove"]))],
    );
    d.reject(Rejection::Contradicted("cleanup_targets_old_lineage"));
    d.inventory(
        "primary",
        R,
        Followup,
        &[("workspace_cleanup_lineage", set(&["old", "remove"]))],
    );
    d.inventory(
        "primary",
        R,
        Settled,
        &[("offline_runtime_rpc_count", int(1))],
    );
    d.reject(Rejection::Contradicted("offline_runtime_rpc_count"));
}

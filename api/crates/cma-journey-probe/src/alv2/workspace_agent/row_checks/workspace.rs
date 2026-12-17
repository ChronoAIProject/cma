use super::*;

pub(super) fn workspace_removed(e: &Evidence<'_>) -> Check {
    e.state_is("final_state", "removed")?;
    e.count_is("stuck_removing_count", 0)?;
    authority_state(e, "workspace_state", "removed")?;
    let workspace = &e.subject(SubjectRole::Primary)?.resource_ref;
    let before = actual::primary(e, Domain::M, Stage::Before)?;
    let settled = actual::primary(e, Domain::M, Stage::Settled)?;
    verdict(
        reconcile::unique_effect(
            before,
            settled,
            "workspace_ids",
            &[],
            std::slice::from_ref(workspace),
        ),
        "removed_workspace_lineage",
    )
}

pub(super) fn workspace_created(e: &Evidence<'_>) -> Check {
    let subject = e.subject(SubjectRole::Primary)?;
    let operation = observe(subject.operation_ref.as_ref(), "workspace_create_operation")?;
    actual::runner_event(e, "dispatch", operation)?;
    let before = actual::primary(e, Domain::M, Stage::Before)?;
    let settled = actual::primary(e, Domain::M, Stage::Settled)?;
    let runtime = actual::primary(e, Domain::R, Stage::Settled)?;
    require(
        actual::id(settled, "workspace_state")?.as_str() == "ready"
            && actual::ids(runtime, "live_workspace_ids")?.contains(&subject.resource_ref),
        "created_workspace_lineage",
    )?;
    verdict(
        reconcile::unique_effect(
            before,
            settled,
            "workspace_ids",
            std::slice::from_ref(&subject.resource_ref),
            &[],
        ),
        "created_workspace_lineage",
    )
}

pub(super) fn tombstone(e: &Evidence<'_>, resource_inventory: &'static str) -> Check {
    let subject = e.subject(SubjectRole::Primary)?;
    let operation = observe(subject.operation_ref.as_ref(), "removal_operation")?;
    let terminal = actual::primary(e, Domain::M, Stage::Terminal)?;
    let settled = actual::primary(e, Domain::M, Stage::Settled)?;
    let followup = actual::primary(e, Domain::M, Stage::Followup)?;
    let tombstone = actual::tuple(terminal, "offline_tombstone_effect")?;
    let [resource, removal, tombstone_id] = tombstone.as_slice() else {
        return Err(Rejection::Contradicted("offline_tombstone_effect"));
    };
    require(
        *resource == &subject.resource_ref
            && *removal == operation
            && actual::ids(terminal, "tombstone_ids")?.contains(tombstone_id)
            && !actual::ids(followup, "tombstone_ids")?.contains(tombstone_id)
            && !actual::ids(settled, resource_inventory)?.contains(resource),
        "lineage_tombstone_consumed",
    )?;
    let runtime = actual::primary(e, Domain::R, Stage::Settled)?;
    require(
        actual::number(runtime, "offline_runtime_rpc_count")? == 0,
        "offline_runtime_rpc_count",
    )?;
    require(
        actual::number(settled, "offline_revive_count")? == 0,
        "offline_revive_count",
    )?;
    actual::event_matches(e, "terminal", terminal, "offline_tombstone_effect")
}

pub(super) fn offline_workspace(e: &Evidence<'_>) -> Check {
    e.count_is("offline_runtime_rpc_count", 0)?;
    e.count_is("offline_revive_count", 0)?;
    e.flag_is("old_directory_present_after_revive", false)?;
    tombstone(e, "workspace_ids")?;
    workspace_cleanup(e)
}

pub(super) fn workspace_cleanup(e: &Evidence<'_>) -> Check {
    let original = e.subject(SubjectRole::Primary)?;
    let operation = observe(original.operation_ref.as_ref(), "removal_operation")?;
    let cleanup = actual::primary(e, Domain::R, Stage::Followup)?;
    require(
        actual::tuple(cleanup, "workspace_cleanup_lineage")? == [&original.resource_ref, operation],
        "cleanup_targets_old_lineage",
    )?;
    require(
        !actual::ids(cleanup, "live_workspace_ids")?.contains(&original.resource_ref),
        "old_directory_absent_after_cleanup",
    )
}

pub(super) fn workspace_namesake(e: &Evidence<'_>) -> Check {
    let original = e.subject(SubjectRole::Primary)?;
    let replacement = e.subject(SubjectRole::Replacement)?;
    let old = &original.resource_ref;
    let new = &replacement.resource_ref;
    require(
        old != new
            && original.owner_ref == replacement.owner_ref
            && observe(e.id("old_workspace_ref"), "old_workspace_ref")? == old.as_str()
            && observe(e.id("new_workspace_ref"), "new_workspace_ref")? == new.as_str(),
        "distinct_workspace_lineage",
    )?;
    let removal = observe(original.operation_ref.as_ref(), "removal_operation")?;
    let creation = observe(replacement.operation_ref.as_ref(), "replacement_operation")?;
    require(removal != creation, "distinct_workspace_lineage")?;
    actual::runner_event(e, "delete_returned", removal)?;
    actual::runner_event(e, "replacement_dispatch", creation)?;
    require(
        e.interval("recreate_gap", "delete_returned", "replacement_dispatch")? < 100_000_000,
        "recreate_gap",
    )?;
    workspace_cleanup(e)?;
    e.flag_is("new_directory_present_after_sweep", true)?;
    let mongo = actual::record(e, replacement, Domain::M, Stage::Settled)?;
    require(
        actual::id(mongo, "workspace_state")?.as_str() == "ready"
            && actual::ids(mongo, "workspace_ids")?.contains(new),
        "replacement_workspace_ready",
    )?;
    let before = actual::record(e, replacement, Domain::R, Stage::Settled)?;
    let after = actual::record(e, replacement, Domain::R, Stage::Followup)?;
    require(
        actual::ids(before, "live_workspace_ids")?.contains(new)
            && actual::ids(after, "live_workspace_ids")?.contains(new),
        "replacement_directory_present",
    )?;
    let marker = actual::id(before, "marker_sha256")?;
    require(
        Sha::new(marker.as_str()).is_ok()
            && marker == actual::id(after, "marker_sha256")?
            && observe(e.id("new_marker_sha256_before"), "new_marker_sha256_before")?
                == marker.as_str()
            && observe(e.id("new_marker_sha256_after"), "new_marker_sha256_after")?
                == marker.as_str(),
        "replacement_marker_preserved",
    )
}

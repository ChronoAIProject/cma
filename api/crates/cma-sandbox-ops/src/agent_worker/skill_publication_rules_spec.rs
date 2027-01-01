verus! {

pub open spec fn skill_parents_rule(original: SkillParents, current: SkillParents, lineage_matches: bool, result: bool) -> bool {
    let comparable = (
        original.sandbox_revision <= current.sandbox_revision,
        original.workspace_revision <= current.workspace_revision,
        original.next_worktree <= current.next_worktree,
        original.worktree_revision <= current.worktree_revision,
    );
    result == (lineage_matches && comparable == (true, true, true, true))
}

pub open spec fn skill_title_value(title: Option<&str>) -> Option<Seq<char>> {
    match title {
        Some(title) => Some(title@),
        None => None,
    }
}

pub open spec fn skill_progress_rule(original: SkillProgress<'_>, current: SkillProgress<'_>, record_equal: bool, preferences_valid: bool, result: bool) -> bool {
    let observation_is_current = record_equal || original.revision < current.revision;
    let preference_change_is_versioned =
        skill_title_value(original.preference_title) == skill_title_value(current.preference_title)
        || original.preference_revision < current.preference_revision;
    result == (
        observation_is_current && preference_change_is_versioned && preferences_valid
        && original.revision <= current.revision
        && original.sequence <= current.sequence
        && original.preference_revision <= current.preference_revision
    )
}

pub open spec fn skill_agent_ready_rule(ready: bool, stopping: bool, deleted: bool, operating: bool, result: bool) -> bool {
    result == ((ready, stopping, deleted, operating) == (true, false, false, false))
}

pub open spec fn skill_lease_rule(holder: &str, claimant: &str, fence: u64, unexpired: bool, result: Option<u64>) -> bool {
    match result {
        Some(own) => own == fence && 0 < own && holder@ == claimant@ && unexpired,
        None => holder@ != claimant@ || fence == 0 || !unexpired,
    }
}

pub open spec fn skill_publication_origin_fence_rule(material: bool, origin: Option<(&str, u64)>, current_fence: Option<u64>, result: bool) -> bool {
    result == (material && origin.is_some() && current_fence.is_some()
        && origin.unwrap().0@.len() > 0 && 1 <= origin.unwrap().1 <= current_fence.unwrap())
}

pub open spec fn skill_authority_presence_rule(configured: bool, captured: bool, result: bool) -> bool {
    result == (configured ==> captured)
}

pub open spec fn skill_authority_identity_rule(original: &str, authorized: &str, result: bool) -> bool {
    result == (original@ == authorized@)
}

pub open spec fn skill_publication_retry_rule(attempt: usize, attempts: usize, result: bool) -> bool {
    result == (attempt as int + 1 < attempts as int)
}

pub open spec fn live_skill_origin_rule(operation: &str, original: u64, claim: u64, result: bool) -> bool {
    result <==> operation@.len() > 0 && 1 <= original <= claim
}

pub open spec fn live_skill_release_rule(requested: Option<&str>, selected: Option<&str>, result: bool) -> bool {
    result <==> requested.is_some() && selected.is_some() && requested.unwrap()@ == selected.unwrap()@
}

pub open spec fn live_skill_needs_restored_rule(sandbox: SandboxStatus, result: bool) -> bool {
    result <==> sandbox != SandboxStatus::Active
}

pub open spec fn live_skill_parents_rule(
    sandbox: SandboxStatus, restored_ready: Option<bool>, delivered: bool,
    workspace: WorkspaceStatus, worktree: WorktreeStatus, result: bool,
) -> bool {
    result <==> (sandbox == SandboxStatus::Active || restored_ready == Some(true))
        && delivered && workspace == WorkspaceStatus::Ready && worktree == WorktreeStatus::Ready
}

pub open spec fn live_skill_runtime_rule(
    binding: Option<(&str, Option<u64>, Option<&str>)>,
    expected: &str, result: Option<(u64, &str)>,
) -> bool {
    match binding {
        Some((runtime, Some(generation), Some(boot))) if runtime@ == expected@ && generation > 0 =>
            result == Some((generation, boot)),
        _ => result.is_none(),
    }
}

pub open spec fn live_skill_reply_rule(
    fence: u64, reported_fence: u64, operation: &str, reported_operation: &str, result: bool,
) -> bool {
    result <==> fence == reported_fence && operation@ == reported_operation@
}

pub open spec fn live_skill_preparation_rule(
    latest: Option<(bool, bool, u32)>, max_attempts: u32, result: LiveSkillRetry,
) -> bool {
    match latest {
        Some((true, false, used)) if used as int + 1 >= max_attempts as int =>
            result == LiveSkillRetry::PreparationExhausted,
        Some((true, false, used)) => result matches LiveSkillRetry::CountPreparation(next) && next as int == used as int + 1,
        _ => result == LiveSkillRetry::Retry,
    }
}

pub open spec fn live_skill_mutation_counters_rule(
    previous_revision: u64, last_sequence: u64, log_count: u64, result: Option<(u64, u64)>,
) -> bool {
    let revision = previous_revision as int + 1;
    let sequence = last_sequence as int + log_count as int;
    match result {
        Some((actual_revision, actual_sequence)) =>
            actual_revision as int == revision && actual_sequence as int == sequence,
        None => revision > u64::MAX as int || sequence > u64::MAX as int,
    }
}

pub open spec fn live_skill_route_rule(reply: LiveSkillReply, upgrade: bool, result: LiveSkillRoute) -> bool {
    let confirms = reply matches LiveSkillReply::Receipt { envelope_matches, installed_matches }
        && envelope_matches && installed_matches == Some(true);
    match result {
        LiveSkillRoute::Installed => confirms,
        LiveSkillRoute::Conflict => (reply is Receipt && !confirms) || reply is Conflict,
        LiveSkillRoute::UpgradeRefused => reply == LiveSkillReply::UpgradeRefused,
        LiveSkillRoute::RuntimeHold => reply == LiveSkillReply::RuntimeHold,
        LiveSkillRoute::Retry => reply == LiveSkillReply::Other
            || (reply == LiveSkillReply::IdentityConflict && !upgrade),
        LiveSkillRoute::Failed(code) => {
            &&& reply == LiveSkillReply::Unsupported && upgrade && code@ == "runtime_skill_version_upgrade_unsupported"@
                || reply == LiveSkillReply::Unsupported && !upgrade && code@ == "runtime_skill_install_unsupported"@
                || reply == LiveSkillReply::Rejected && upgrade && code@ == "runtime_skill_upgrade_rejected"@
                || reply == LiveSkillReply::Rejected && !upgrade && code@ == "runtime_skill_install_rejected"@
                || reply == LiveSkillReply::IdentityConflict && upgrade && code@ == "runtime_skill_upgrade_conflict"@
        },
    }
}

pub open spec fn live_skill_terminal_rule(error: Option<&str>, result: LiveSkillTerminal<'_>) -> bool {
    match result {
        LiveSkillTerminal::Installed => error is None,
        LiveSkillTerminal::Failed(reason) => error == Some(reason),
    }
}

}

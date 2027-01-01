use super::reply_policy::{hosted_git_revision_id_rule, hosted_command_receipts_rule};
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn file_read_receipt_rule(
    requested_path: &str, returned_path: &str, maximum_bytes: u64, returned_bytes: u64, result: bool,
) -> bool {
    result == (requested_path@ == returned_path@ && returned_bytes <= maximum_bytes)
}

pub open spec fn hosted_mutation_receipt_rule(
    expected_fence: u64, expected_id: &str, actual_fence: u64, actual_id: &str, result: bool,
) -> bool {
    result == (expected_fence == actual_fence && expected_id@ == actual_id@)
}

pub open spec fn prepared_slot_workspace_rule(workspace: &str, retained: &str, result: bool) -> bool {
    result == (workspace@ == retained@)
}

pub open spec fn hosted_reopen_outcome_rule(
    expected: Option<&str>, outcome: HostedReopenOutcome<'_>, valid: bool,
) -> bool {
    valid == (expected is Some && match outcome {
        HostedReopenOutcome::Reopened(conversation) => conversation@ == expected->0@,
        HostedReopenOutcome::Fault(code) => code@.len() > 0,
    })
}

pub open spec fn hosted_stop_receipt_rule(
    requested: &str, observed: &str, live_processes: u32, valid: bool,
) -> bool {
    valid == (requested@ == observed@ && live_processes == 0)
}

pub open spec fn hosted_reopen_receipt_rule(
    requested: &str, observed: &str, conversation: &str, outcome: HostedReopenOutcome<'_>,
    valid: bool,
) -> bool {
    let evidence = match outcome {
        HostedReopenOutcome::Reopened(actual) => actual@ == conversation@,
        HostedReopenOutcome::Fault(code) => code@.len() > 0,
    };
    valid == (requested@ == observed@ && evidence)
}

pub open spec fn hosted_transport_workspace_identity_rule(
    id: &str, name: &str, observed_id: &str, observed_name: &str, valid: bool,
) -> bool {
    valid == (id@ == observed_id@ && name@ == observed_name@)
}

pub open spec fn hosted_transport_workspace_source_rule(
    source: HostedWorkspaceSource<'_>, observed: Option<&str>, valid: bool,
) -> bool {
    match source {
        HostedWorkspaceSource::PublicSnapshot(requested) =>
            valid == (observed is Some && requested@ == observed->0@),
        HostedWorkspaceSource::Snapshot => match observed {
            Some(actual) => hosted_git_revision_id_rule(actual.spec_bytes(), valid),
            None => !valid,
        },
        HostedWorkspaceSource::None => valid == (observed is None),
    }
}

pub open spec fn hosted_resource_slot_rule(requested: &str, observed: &str, valid: bool) -> bool {
    valid == (requested@ == observed@)
}

pub open spec fn hosted_resource_operation_rule(
    requested: Option<&str>, observed: Option<&str>, valid: bool,
) -> bool {
    valid == (observed is Some && (requested is Some ==> requested->0@ == observed->0@))
}

pub open spec fn hosted_resource_requested_base_rule(
    requested: &str, observed: &str, requested_object: bool, valid: bool,
) -> bool {
    hosted_git_revision_id_rule(requested.spec_bytes(), requested_object)
        && valid == (requested_object ==> requested@ == observed@)
}

pub open spec fn hosted_resource_base_rule(requested: &str, observed: &str, valid: bool) -> bool {
    ||| !valid && hosted_git_revision_id_rule(observed.spec_bytes(), false)
    ||| hosted_git_revision_id_rule(observed.spec_bytes(), true)
        && exists|requested_object: bool|
            #[trigger] hosted_resource_requested_base_rule(requested, observed, requested_object, valid)
}

pub open spec fn hosted_file_mutation_paths_rule(
    requested: &str, observed: &str, destination: Option<(&str, &str)>, valid: bool,
) -> bool {
    valid == (requested@ == observed@
        && (destination is Some ==> (destination->0).0@ == (destination->0).1@))
}

pub open spec fn hosted_file_list_receipt_rule(
    directory: &str, observed: &str, count: usize, limit: usize, valid: bool,
) -> bool {
    valid == (directory@ == observed@ && count <= limit)
}

pub open spec fn hosted_file_list_entry_name(name: Seq<u8>) -> bool {
    name.len() > 0
        && !(name.len() == 1 && name[0] == 46u8)
        && !(name.len() == 2 && name[0] == 46u8 && name[1] == 46u8)
        && forall|i: int| 0 <= i < name.len() ==> #[trigger] name[i] != 47u8
}

pub open spec fn hosted_file_list_entry_rule(
    directory: Seq<u8>, name: Seq<u8>, path: Seq<u8>, valid: bool,
) -> bool {
    let location = if directory.len() == 0 {
        name.is_prefix_of(path) && name.len() == path.len()
    } else {
        let tail = path.subrange(directory.len() as int + 1, path.len() as int);
        directory.is_prefix_of(path) && directory.len() < path.len()
            && path[directory.len() as int] == 47u8
            && name.is_prefix_of(tail) && name.len() == tail.len()
    };
    valid == (hosted_file_list_entry_name(name) && location)
}

pub open spec fn hosted_file_write_size_rule(decoded: u64, observed: u64, valid: bool) -> bool {
    valid == (decoded == observed)
}

pub open spec fn hosted_receipt_digest_rule(computed: &str, observed: &str, valid: bool) -> bool {
    valid == (computed@ == observed@)
}

pub open spec fn hosted_browser_receiver_rule(
    slot: &str, boot: &str, observed_slot: &str, observed_boot: &str, valid: bool,
) -> bool {
    valid == (slot@ == observed_slot@ && boot@ == observed_boot@)
}

pub open spec fn hosted_browser_control_refs_rule(
    context: Option<&str>, observed_context: &str,
    operation: Option<&str>, observed_operation: Option<&str>, valid: bool,
) -> bool {
    let context_matches = context is None || context->0@ == observed_context@;
    let operation_matches = (operation is Some && observed_operation is Some
        && operation->0@ == observed_operation->0@) || (operation is None && observed_operation is None);
    valid == (context_matches && operation_matches)
}

pub open spec fn hosted_browser_observation_context_rule(
    context: Option<&str>, observed_context: Option<&str>, state: BrowserState, has_frame: bool,
    valid: bool,
) -> bool {
    let same_context = context is None || (observed_context is Some && context->0@ == observed_context->0@);
    let no_active_frame = !has_frame && (state is Paused || state is NotEnabled || state is Unsupported);
    valid == (same_context || no_active_frame)
}

pub open spec fn hosted_resource_stall_rule(stall: Option<u16>, valid: bool) -> bool {
    valid == (stall is None || stall->0 <= 1_000)
}

pub open spec fn hosted_reopen_slot_seen(plans: Seq<(&str, &str)>, count: int, id: Seq<char>) -> bool {
    exists|i:int| 0 <= i < count && (#[trigger] plans[i]).0@ == id
}

pub open spec fn hosted_reopen_slots_unique(plans: Seq<(&str, &str)>, count: int) -> bool {
    forall|i: int, j: int| 0 <= i < j < count ==>
        (#[trigger] plans[i]).0@ != (#[trigger] plans[j]).0@
}

pub open spec fn hosted_reopen_batch_entry(
    planned: (&str, &str),
    received: (&str, HostedReopenOutcome<'_>),
) -> bool {
    planned.0@ == received.0@ && match received.1 {
        HostedReopenOutcome::Reopened(conversation) => conversation@ == planned.1@,
        HostedReopenOutcome::Fault(code) => code@.len() > 0,
    }
}

pub open spec fn hosted_reopen_batch_rule(
    plans: Seq<(&str, &str)>,
    replies: Seq<(&str, HostedReopenOutcome<'_>)>,
    valid: bool,
) -> bool {
    valid == (plans.len() == replies.len()
        && hosted_reopen_slots_unique(plans, plans.len() as int)
        && forall|i: int| 0 <= i < plans.len() ==> hosted_reopen_batch_entry(#[trigger] plans[i], replies[i]))
}

pub open spec fn hosted_prepared_session_rule(requested: &str, observed: &str, stream: &[u8; 16], valid: bool) -> bool {
    valid == (requested@ == observed@
        && crate::acp_session_validation::acp_session_identity_rule(observed, Ok(()))
        && exists|i: int| 0 <= i < 16 && (#[trigger] stream@[i]) != 0)
}


pub open spec fn hosted_workspace_receipt_admission_rule(
    id: &str, name: &str, source: HostedWorkspaceSource<'_>, receipt: WorkspaceReceiptView<'_>, valid: bool,
) -> bool {
    valid <==> (hosted_transport_workspace_identity_rule(id, name, receipt.id, receipt.name, true)
        && receipt.absolute_path
        && hosted_git_revision_id_rule(receipt.resolved_commit@, true)
        && hosted_transport_workspace_source_rule(source, receipt.source_commit, true))
}

pub open spec fn hosted_resource_receipt_admission_rule(
    agent: &str, observed: &str, operation: Option<&str>, base: &str, observed_base: &str,
    facts: HostedResourceReceiptFacts<'_>, plan: HostedResourceReceiptPlan,
) -> bool {
    plan == if !hosted_resource_slot_rule(agent, observed, true) {
        HostedResourceReceiptPlan::Refuse
    } else {
        match facts {
            HostedResourceReceiptFacts::InspectShape => HostedResourceReceiptPlan::ReadShape,
            HostedResourceReceiptFacts::PathShape { worktree_absolute, home_absolute } => {
                if worktree_absolute && home_absolute { HostedResourceReceiptPlan::ReadBranch }
                else { HostedResourceReceiptPlan::Refuse }
            }
            HostedResourceReceiptFacts::LookupBranch(branch) => {
                if hosted_resource_operation_rule(operation, branch, true) && hosted_resource_base_rule(base, observed_base, true) {
                    HostedResourceReceiptPlan::ReadWorktreeSuffix
                } else { HostedResourceReceiptPlan::Refuse }
            }
            HostedResourceReceiptFacts::InspectWorktreeSuffix(matches) => {
                if matches { HostedResourceReceiptPlan::ReadHomeSuffix } else { HostedResourceReceiptPlan::Refuse }
            }
            HostedResourceReceiptFacts::InspectHomeSuffix(matches) => {
                if matches { HostedResourceReceiptPlan::Accept } else { HostedResourceReceiptPlan::Refuse }
            }
        }
    }
}

pub open spec fn hosted_prepared_install_evidence_rule(computed: &str, observed: &str, receipts: Seq<CommandReceipt>, expected: usize, valid: bool) -> bool {
    valid <==> (hosted_receipt_digest_rule(computed, observed, true) && hosted_command_receipts_rule(receipts, expected, true))
}

#[verifier::prophetic]
pub open spec fn hosted_mutation_evidence_unique<F: FnOnce() -> bool>(evidence: F) -> bool {
    !(evidence.ensures((), true) && evidence.ensures((), false))
}

#[verifier::prophetic]
pub open spec fn hosted_mutation_admission_rule<F: FnOnce() -> bool>(
    expected_fence: u64, expected_id: &str, actual_fence: u64, actual_id: &str,
    evidence: F, valid: bool,
) -> bool {
    if expected_fence == actual_fence && expected_id@ == actual_id@ {
        evidence.ensures((), valid)
    } else {
        !valid
    }
}

pub open spec fn hosted_mutation_home_admission_rule(required: bool, facts: HostedMutationHomeFacts<'_>, plan: HostedMutationHomePlan<'_>) -> bool {
    plan == if !required {
        HostedMutationHomePlan::Accepted
    } else {
        match facts {
            HostedMutationHomeFacts::BeforeHome => HostedMutationHomePlan::ReadHome,
            HostedMutationHomeFacts::Home { configured, fixture } => {
                if configured is Some { HostedMutationHomePlan::InspectReceipt(configured->0) }
                else if fixture is Some { HostedMutationHomePlan::InspectReceipt(fixture->0) }
                else { HostedMutationHomePlan::MissingHome }
            }
            HostedMutationHomeFacts::Receipt(valid) => if valid {
                HostedMutationHomePlan::Accepted
            } else {
                HostedMutationHomePlan::Mismatch
            },
        }
    }
}

pub open spec fn hosted_mutation_evidence_admission_rule(evidence: HostedMutationEvidence, valid: bool) -> bool {
    use HostedMutationEvidence::*;
    valid <==> match evidence {
        Bootstrap { workspace, commands } => workspace && commands,
        BootstrapPrepared(accepted) => accepted,
        InitializeWorkspace { workspace, commands } => workspace && commands,
        RemoveWorkspace(accepted) => accepted,
        OpenComplete { resources, session } => resources && session,
        PurgeSlot(accepted) => accepted,
        RestoreAndReopen(accepted) => accepted,
        PrepareResources { resources, session } => resources && session,
        Restart(accepted) => accepted,
        Stop(accepted) => accepted,
        InstallSkill(accepted) => accepted,
        RotateCredential(installed) => installed,
        Mismatched => false,
    }
}

pub open spec fn hosted_reply_admission_rule(evidence: HostedReplyEvidence, valid: bool) -> bool {
    use HostedReplyEvidence::*;
    valid <==> match evidence {
        BrowserControl { receiver, references, context_id, control } => receiver && references && context_id && control,
        Browser { receiver, observation, context } => receiver && observation && context,
        UploadAgentAttachment(accepted) => accepted,
        ListAgentFiles { header, entries } => header && entries,
        ReadAgentFile { receipt, content } => receipt && content,
        WriteAgentFile { receipt, digest_shape, decoded, size, digest } => receipt && digest_shape && decoded && size && digest,
        RenameAgentFile(accepted) => accepted,
        DeleteAgentFile(accepted) => accepted,
        CacheSkillArchive(accepted) => accepted,
        ToolProxyStatus(accepted) => accepted,
        RuntimeStatus(accepted) => accepted,
        PreparedAgentStatus(accepted) => accepted,
        Resources(accepted) => accepted,
        Failure(accepted) => accepted,
        Mismatched => false,
    }
}

#[verifier::prophetic]
pub open spec fn hosted_file_entry_accepted<F: Fn(&str) -> bool>(directory: &str, entry: (&str, &str), path_valid: F) -> bool {
    path_valid.ensures((entry.1,), true) && hosted_file_list_entry_rule(directory.spec_bytes(), entry.0.spec_bytes(), entry.1.spec_bytes(), true)
}

#[verifier::prophetic]
pub open spec fn hosted_file_entries_validator_defined<F: Fn(&str) -> bool>(entries: Seq<(&str, &str)>, path_valid: F) -> bool {
    forall|i: int| 0 <= i < entries.len() ==> {
        let path = (#[trigger] entries[i]).1;
        path_valid.requires((path,)) && !(path_valid.ensures((path,), true) && path_valid.ensures((path,), false))
    }
}

#[verifier::prophetic]
pub open spec fn hosted_file_entries_admission_rule<F: Fn(&str) -> bool>(directory: &str, entries: Seq<(&str, &str)>, path_valid: F, valid: bool) -> bool {
    valid <==> forall|i: int| 0 <= i < entries.len() ==> #[trigger] hosted_file_entry_accepted(directory, entries[i], path_valid)
}
}

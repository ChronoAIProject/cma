use cma_operation_runner::fenced_timeout::create_workspace_target_continuation::*;
use cma_operation_runner::workspace::runtime::RuntimeReply;
use cma_runtime_wire::wire::v4::InitializeWorkspaceFailureEvidence;
use vstd::prelude::*;

verus! {

pub fn check_workspace_initialization_inspection() {
    let found = workspace_initialization_inspection::<u64,u64,u64>(WorkspaceInitializationInspection::Found {parent:7,runtime:9});
    let retired = workspace_initialization_inspection::<u64,u64,u64>(WorkspaceInitializationInspection::Failed {failure:31,class:"workspace_parent_retired",retryable:false});
    let retried = workspace_initialization_inspection::<u64,u64,u64>(WorkspaceInitializationInspection::Failed {failure:41,class:"workspace_parent_retired",retryable:true});
    let other = workspace_initialization_inspection::<u64,u64,u64>(WorkspaceInitializationInspection::Failed {failure:43,class:"other",retryable:false});
    proof {reveal_strlit("workspace_parent_retired");reveal_strlit("other");}
    assert((found matches WorkspaceInitializationInspectionAction::Request {parent:7,runtime:9}) && (retired matches WorkspaceInitializationInspectionAction::Refused {failure:31,retryable:false}) && (retried matches WorkspaceInitializationInspectionAction::Refused {failure:41,retryable:true}) && (other matches WorkspaceInitializationInspectionAction::Refused {failure:43,retryable:true})); // checks workspace_initialization_inspection_result with create_workspace_target_continuation_client::check_workspace_initialization_inspection in create_workspace_target_continuation::inspection_retains_failure_and_conclusive_retirement
}

pub fn check_workspace_initialization_target() {
    let request = workspace_initialization_target::<u64,u64,u64,u64,u64>(WorkspaceInitializationTargetObservation::Request {parent:7,runtime:9,observed:Ok(11)});
    let error = workspace_initialization_target::<u64,u64,u64,u64,u64>(WorkspaceInitializationTargetObservation::Request {parent:7,runtime:9,observed:Err(31)});
    let missing = workspace_initialization_target::<u64,u64,u64,u64,u64>(WorkspaceInitializationTargetObservation::Owner {parent:7,runtime:9,request:11,owner:None});
    let ready = workspace_initialization_target::<u64,u64,u64,u64,u64>(WorkspaceInitializationTargetObservation::Owner {parent:7,runtime:9,request:11,owner:Some(13)});
    assert((request matches WorkspaceInitializationTargetAction::ConfirmOwner {parent:7,runtime:9,request:11}) && (error matches WorkspaceInitializationTargetAction::RequestRefused(31)) && missing is OwnerMissing && (ready matches WorkspaceInitializationTargetAction::Pin {parent:7,runtime:9,request:11,owner:13})); // checks workspace_initialization_target_result with create_workspace_target_continuation_client::check_workspace_initialization_target in create_workspace_target_continuation::request_then_owner_selects_exact_target_or_error
}

pub fn check_workspace_initialization_reply(proof:&InitializeWorkspaceFailureEvidence) {
    let discarded = workspace_initialization_reply(WorkspaceInitializationAdapterReply::Discard(proof));
    let stale = workspace_initialization_reply(WorkspaceInitializationAdapterReply::Stale);
    let unavailable = workspace_initialization_reply(WorkspaceInitializationAdapterReply::Unavailable);
    assert((discarded matches RuntimeReply::Discard(actual) && actual == proof) && stale is Stale && unavailable is Unavailable); // checks workspace_initialization_reply_result with create_workspace_target_continuation_client::check_workspace_initialization_reply in create_workspace_target_continuation::reply_retains_exact_discard_and_separate_stale
}

pub fn check_workspace_initialization_discard() {
    let confirmed = workspace_initialization_discard::<u64,u64>(31,Some(17));
    let unavailable = workspace_initialization_discard::<u64,u64>(31,None);
    assert((confirmed matches WorkspaceInitializationDiscard::Publish(17)) && (unavailable matches WorkspaceInitializationDiscard::Retry(31))); // checks workspace_initialization_discard_result with create_workspace_target_continuation_client::check_workspace_initialization_discard in create_workspace_target_continuation::actual_discard_publishes_and_other_error_retries
}

}

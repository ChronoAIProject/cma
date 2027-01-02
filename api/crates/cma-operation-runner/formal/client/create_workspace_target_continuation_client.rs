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


pub fn check_workspace_initialization_failure(proof: &InitializeWorkspaceFailureEvidence) {
    let stale = workspace_initialization_failure(WorkspaceInitializationFailure::StaleFence);
    let discarded = workspace_initialization_failure(WorkspaceInitializationFailure::InitializeWorkspaceDiscarded(proof));
    let error0 = workspace_initialization_failure(WorkspaceInitializationFailure::PromptNotWritten);
    let error1 = workspace_initialization_failure(WorkspaceInitializationFailure::InputAuthorityUnavailable);
    let error2 = workspace_initialization_failure(WorkspaceInitializationFailure::Unavailable);
    let error3 = workspace_initialization_failure(WorkspaceInitializationFailure::DesktopStarting);
    let error4 = workspace_initialization_failure(WorkspaceInitializationFailure::DesktopFailed);
    let error5 = workspace_initialization_failure(WorkspaceInitializationFailure::NativeClaimNotReady);
    let error6 = workspace_initialization_failure(WorkspaceInitializationFailure::Rejected);
    let error7 = workspace_initialization_failure(WorkspaceInitializationFailure::AdmittedSandboxSpecDrift);
    let error8 = workspace_initialization_failure(WorkspaceInitializationFailure::NativePoolConfigurationDrift);
    let error9 = workspace_initialization_failure(WorkspaceInitializationFailure::NativePoolBindingUidMismatch);
    let error10 = workspace_initialization_failure(WorkspaceInitializationFailure::NativePoolTargetWatermarkDrift);
    let error11 = workspace_initialization_failure(WorkspaceInitializationFailure::NativePoolTargetSuperseded);
    let error12 = workspace_initialization_failure(WorkspaceInitializationFailure::NativePoolDrainUnrecordedClaim);
    let error13 = workspace_initialization_failure(WorkspaceInitializationFailure::NativePoolDrainAttachedMember);
    let error14 = workspace_initialization_failure(WorkspaceInitializationFailure::NativePoolDefinitionAbsent);
    let error15 = workspace_initialization_failure(WorkspaceInitializationFailure::AccessRevoked);
    let error16 = workspace_initialization_failure(WorkspaceInitializationFailure::SkillUpgradeRefused);
    let error17 = workspace_initialization_failure(WorkspaceInitializationFailure::OperationIdentityConflict);
    let error18 = workspace_initialization_failure(WorkspaceInitializationFailure::RuntimeLedgerHold);
    let error19 = workspace_initialization_failure(WorkspaceInitializationFailure::RuntimeStartupHold);
    let error20 = workspace_initialization_failure(WorkspaceInitializationFailure::AtCapacity);
    let error21 = workspace_initialization_failure(WorkspaceInitializationFailure::TransactionCleanupCapacityExhausted);
    let error22 = workspace_initialization_failure(WorkspaceInitializationFailure::RuntimeCapacity);
    let error23 = workspace_initialization_failure(WorkspaceInitializationFailure::Unsupported);
    let error24 = workspace_initialization_failure(WorkspaceInitializationFailure::RuntimeContractMismatch);
    let error25 = workspace_initialization_failure(WorkspaceInitializationFailure::RuntimeTargetStartupExited);
    assert(stale is Stale && (discarded matches RuntimeReply::Discard(actual) && actual == proof) && error0 is Unavailable && error1 is Unavailable && error2 is Unavailable && error3 is Unavailable && error4 is Unavailable && error5 is Unavailable && error6 is Unavailable && error7 is Unavailable && error8 is Unavailable && error9 is Unavailable && error10 is Unavailable && error11 is Unavailable && error12 is Unavailable && error13 is Unavailable && error14 is Unavailable && error15 is Unavailable && error16 is Unavailable && error17 is Unavailable && error18 is Unavailable && error19 is Unavailable && error20 is Unavailable && error21 is Unavailable && error22 is Unavailable && error23 is Unavailable && error24 is Unavailable && error25 is Unavailable); // checks workspace_initialization_failure_result with create_workspace_target_continuation_client::check_workspace_initialization_failure in create_workspace_target_continuation::actual_initialization_failure_tags_preserve_exact_discard
}

}

verus! {

// Each file-read diagnostic stage retains its exact public label.
pub open spec fn file_read_stage_label(stage: Stage, label: &str) -> bool {
    &&& (stage is Authorization) == (label@ == "auth"@)
    &&& (stage is RuntimeStatus) == (label@ == "runtime_status"@)
    &&& (stage is HomeBeforeStatus) == (label@ == "home_before_status"@)
    &&& (stage is HomeAfterStatus) == (label@ == "home_after_status"@)
    &&& (stage is RuntimeRead) == (label@ == "runtime_read"@)
    &&& (stage is ReadBinding) == (label@ == "read_binding"@)
    &&& (stage is ReadBindingReused) == (label@ == "read_binding_reused"@)
    &&& (stage is ReadPolicy) == (label@ == "read_policy"@)
    &&& (stage is ReceiptValidation) == (label@ == "receipt_validation"@)
    &&& (stage is StatusEndpoint) == (label@ == "status_endpoint"@)
    &&& (stage is ReadEndpoint) == (label@ == "read_endpoint"@)
    &&& (stage is StatusControl) == (label@ == "status_control"@)
    &&& (stage is ReadControl) == (label@ == "read_control"@)
    &&& (stage is StatusPostValidation) == (label@ == "status_post_validation"@)
    &&& (stage is FinalFence) == (label@ == "final_fence"@)
}

// Each file-read diagnostic outcome retains its exact public label.
pub open spec fn file_read_outcome_label(outcome: Outcome, label: &str) -> bool {
    &&& (outcome is Completed) == (label@ == "completed"@)
    &&& (outcome is Error) == (label@ == "error"@)
    &&& (outcome is Cancelled) == (label@ == "cancelled"@)
}


pub open spec fn file_read_transport_stage_rule(
    operation: FileReadTransport, phase: TransportPhase, stage: Option<Stage>,
) -> bool {
    &&& (stage == Some(Stage::StatusEndpoint) <==> operation is Status && phase is Endpoint)
    &&& (stage == Some(Stage::ReadEndpoint) <==> operation is Read && phase is Endpoint)
    &&& (stage == Some(Stage::StatusControl) <==> operation is Status && phase is Control)
    &&& (stage == Some(Stage::ReadControl) <==> operation is Read && phase is Control)
    &&& (stage.is_none() <==> operation is Other)
}

pub open spec fn file_read_elapsed_rule(observed: u128, micros: u64) -> bool {
    &&& micros as int <= observed
    &&& (observed <= u64::MAX ==> micros as int == observed)
    &&& (u64::MAX < observed ==> micros == u64::MAX)
}

pub open spec fn file_read_outcome_rule<T, E>(result: &Result<T, E>, outcome: Outcome) -> bool {
    &&& (outcome is Completed <==> result.is_ok())
    &&& (outcome is Error <==> result.is_err())
}


}

use std::future::Future;

use cma_runtime_wire::agent::RuntimeOptions;
use cma_runtime_wire::runtime_status::RuntimeStatus;
use cma_runtime_wire::wire::{
    FencedRequest, RequestFrame, ResponseFrame, WireFailure, WireOperation,
};

use super::exchange_policy::{
    exchange_reply_matches, live_receiver_matches, mutation_origin, open_options,
    required_receiver, retained_home_matches, retained_target, MutationOrigin, OpenOptions,
    RequiredReceiver, RetainedTarget,
};

pub struct RetainedRuntime<'a, Home> {
    pub sandbox: &'a str,
    pub generation: u64,
    pub home: Option<&'a Home>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExchangeRefusal {
    MissingProvenance,
    InvalidAuthority,
    AccessRevoked,
    CredentialMode,
    RequiredFields,
}

// formal: blocked — Correlate the original request and response operations. | Runtime transport and Wire frames | Apply exchange_reply_matches to the actual success or failure operation before exposing it. | hosted_exchange::exchange_correlates_success_and_failure
pub async fn exchange_control<E, Transport>(
    frame: RequestFrame,
    transport: impl FnOnce(RequestFrame) -> Transport,
    failure_error: impl FnOnce(WireFailure) -> E,
    unexpected: impl FnOnce(WireOperation) -> E,
) -> Result<ResponseFrame, E>
where
    Transport: Future<Output = Result<ResponseFrame, E>>,
{
    let operation = frame.operation();
    let response = transport(frame).await?;
    if let ResponseFrame::Failure(failure) = response {
        if !exchange_reply_matches(operation, Some(failure.operation)) {
            return Err(unexpected(operation));
        }
        return Err(failure_error(failure));
    }
    let observed = received_operation(&response);
    if !exchange_reply_matches(operation, observed) {
        return Err(unexpected(operation));
    }
    Ok(response)
}

// formal: blocked — Validate request provenance before reading state and inspect its original Home only when required. | Retained state lookup and Home identity decoding | Apply mutation_origin, retained_target and retained_home_matches in order. | hosted_exchange::retained_target_checks_before_reading_home
pub async fn verify_mutation_target<Payload, State, Home, E>(
    request: &FencedRequest<Payload>,
    read_state: impl Future<Output = Result<State, E>>,
    observe: impl for<'a> FnOnce(&'a State) -> RetainedRuntime<'a, Home>,
    home_identity: impl FnOnce(&Home) -> Result<String, E>,
    refuse: impl Fn(ExchangeRefusal) -> E,
) -> Result<State, E> {
    let provenance = request
        .provenance
        .as_ref()
        .map(|provenance| (provenance.originating_fence, &provenance.runtime));
    let receiver = match mutation_origin(provenance, request.authority_fence) {
        MutationOrigin::Missing => return Err(refuse(ExchangeRefusal::MissingProvenance)),
        MutationOrigin::Invalid => return Err(refuse(ExchangeRefusal::InvalidAuthority)),
        MutationOrigin::Receiver(receiver) => receiver,
    };

    let state = read_state.await?;
    let retained = observe(&state);
    match retained_target(
        (&receiver.sandbox_id, receiver.generation),
        (retained.sandbox, retained.generation),
        retained.home,
    ) {
        RetainedTarget::Changed => return Err(refuse(ExchangeRefusal::AccessRevoked)),
        RetainedTarget::NoHome => {}
        RetainedTarget::VerifyHome(home) => {
            let observed = home_identity(home)?;
            if !retained_home_matches(&receiver.home_identity, &observed) {
                return Err(refuse(ExchangeRefusal::AccessRevoked));
            }
        }
    }
    Ok(state)
}

// formal: blocked — Read the live supervisor after obtaining the original request receiver. | Status exchange and Wire records | Apply required_receiver and live_receiver_matches to the actual retained identity and status. | hosted_exchange::live_receiver_checks_all_coordinates
pub async fn inspect_mutation_receiver<Payload, E>(
    request: &FencedRequest<Payload>,
    inspect: impl Future<Output = Result<RuntimeStatus, E>>,
    refuse: impl Fn(ExchangeRefusal) -> E,
) -> Result<RuntimeStatus, E> {
    let receiver = match required_receiver(request.provenance.as_ref().map(|p| &p.runtime)) {
        RequiredReceiver::Missing => return Err(refuse(ExchangeRefusal::MissingProvenance)),
        RequiredReceiver::Receiver(receiver) => receiver,
    };
    let status = inspect.await?;
    if !live_receiver_matches(
        (
            &receiver.sandbox_id,
            receiver.generation,
            &receiver.home_identity,
            &receiver.boot_id,
        ),
        (
            &status.sandbox_id,
            status.generation,
            &status.home_identity,
            &status.boot_id,
        ),
    ) {
        return Err(refuse(ExchangeRefusal::AccessRevoked));
    }
    Ok(status)
}

// formal: blocked — Read the retained credential mode before checking the original options. | Retained state lookup and Wire RuntimeOptions | Pass the actual mode and original text to open_options. | hosted_exchange::options_keep_unicode_slots_and_absolute_paths
pub async fn validate_options<E>(
    options: &RuntimeOptions,
    read_mode: impl Future<Output = Result<bool, E>>,
    refuse: impl FnOnce(ExchangeRefusal) -> E,
) -> Result<(), E> {
    let retained_mode = read_mode.await?;
    match open_options(
        options.own_credential,
        retained_mode,
        options.slot.as_str(),
        &options.working_directory,
        &options.home_directory,
    ) {
        OpenOptions::CredentialMode => Err(refuse(ExchangeRefusal::CredentialMode)),
        OpenOptions::RequiredFields => Err(refuse(ExchangeRefusal::RequiredFields)),
        OpenOptions::Accepted => Ok(()),
    }
}

// formal: blocked — Project the actual Wire response variant to its original operation. | Wire ResponseFrame | Retain the per-variant comparison input, including the failure's original tag. | hosted_exchange::exchange_correlates_success_and_failure
pub fn received_operation(response: &ResponseFrame) -> Option<WireOperation> {
    let operation = match response {
        ResponseFrame::Browser(_) => WireOperation::Browser,
        ResponseFrame::BrowserControl(_) => WireOperation::BrowserControl,
        ResponseFrame::UploadAgentAttachment(_) => WireOperation::UploadAgentAttachment,
        ResponseFrame::ListAgentFiles(_) => WireOperation::ListAgentFiles,
        ResponseFrame::ReadAgentFile(_) => WireOperation::ReadAgentFile,
        ResponseFrame::WriteAgentFile(_) => WireOperation::WriteAgentFile,
        ResponseFrame::DeleteAgentFile(_) => WireOperation::DeleteAgentFile,
        ResponseFrame::RenameAgentFile(_) => WireOperation::RenameAgentFile,
        ResponseFrame::CacheSkillArchive { .. } => WireOperation::CacheSkillArchive,
        ResponseFrame::RuntimeStatus(_) => WireOperation::RuntimeStatus,
        ResponseFrame::PreparedAgentStatus(_) => WireOperation::PreparedAgentStatus,
        ResponseFrame::ToolProxyStatus(_) => WireOperation::ToolProxyStatus,
        ResponseFrame::Resources(_) => WireOperation::Resources,
        ResponseFrame::Failure(failure) => failure.operation,
        // Reject legacy responses while A1 removes their wire declarations.
        #[allow(unreachable_patterns)]
        _ => return None,
    };
    Some(operation)
}

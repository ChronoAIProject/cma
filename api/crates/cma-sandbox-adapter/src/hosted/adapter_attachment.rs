use std::future::Future;

use cma_runtime_wire::agent_attachment::{
    AgentAttachmentReceipt, AgentAttachmentRequest, AgentAttachmentUpload,
};
use cma_runtime_wire::home_volume::HomeVolumeMode;
use cma_runtime_wire::runtime_failure::WireValueError;
use cma_runtime_wire::runtime_status::RuntimeStatus;
use cma_runtime_wire::wire::{RequestFrame, ResponseFrame};

use super::attachment_upload_policy::{
    attachment_home_admission, attachment_process_admission, AttachmentHomeAdmission,
    AttachmentHomeMode, AttachmentProcessAdmission,
};

pub struct AttachmentRuntime<Home> {
    pub sandbox_id: String,
    pub generation: u64,
    pub home: Option<(Home, HomeVolumeMode)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttachmentUploadRefusal {
    Unsupported,
    RuntimeChanged,
    ProcessChanged,
    UnexpectedReply,
}

// formal: blocked — Validate the content before effects and verify the original Home after the exact receipt. | Wire content and receipt validation and the supplied runtime and Home operations | The checked attachment rules own retained Home, runtime identity and process admission. | attachment_upload::attachment_upload_preserves_admission_and_effect_order
pub async fn upload_attachment<E, Home, ReadState, Inspect, Exchange, VerifyHome>(
    request: &AgentAttachmentRequest,
    content: Vec<u8>,
    read_state: ReadState,
    inspect: impl FnOnce() -> Inspect,
    exchange: impl FnOnce(RequestFrame) -> Exchange,
    verify_home: impl FnOnce(Home) -> VerifyHome,
    refuse: impl FnOnce(AttachmentUploadRefusal) -> E,
) -> Result<AgentAttachmentReceipt, E>
where
    E: From<WireValueError>,
    ReadState: Future<Output = Result<AttachmentRuntime<Home>, E>>,
    Inspect: Future<Output = Result<RuntimeStatus, E>>,
    Exchange: Future<Output = Result<ResponseFrame, E>>,
    VerifyHome: Future<Output = Result<(), E>>,
{
    request.validate_content(&content)?;
    let state = read_state.await?;
    let home = state.home.map(|(home, mode)| (home, home_mode(mode)));
    let home = match attachment_home_admission(
        home,
        (&state.sandbox_id, state.generation),
        (&request.sandbox_id, request.runtime_generation),
    ) {
        AttachmentHomeAdmission::Unsupported => {
            return Err(refuse(AttachmentUploadRefusal::Unsupported));
        }
        AttachmentHomeAdmission::RuntimeChanged => {
            return Err(refuse(AttachmentUploadRefusal::RuntimeChanged));
        }
        AttachmentHomeAdmission::Accepted(home) => home,
    };

    let status = inspect().await?;
    match attachment_process_admission(
        status.agent_attachment_upload,
        &status.boot_id,
        &request.boot_id,
        status.credential_ready,
        status.restore_pending,
    ) {
        AttachmentProcessAdmission::Unsupported => {
            return Err(refuse(AttachmentUploadRefusal::Unsupported));
        }
        AttachmentProcessAdmission::ProcessChanged => {
            return Err(refuse(AttachmentUploadRefusal::ProcessChanged));
        }
        AttachmentProcessAdmission::Accepted => {}
    }

    let upload = AgentAttachmentUpload::new(request.clone(), &content)?;
    let response = exchange(RequestFrame::UploadAgentAttachment(upload)).await?;
    let receipt = attachment_reply(response)
        .ok_or_else(|| refuse(AttachmentUploadRefusal::UnexpectedReply))?;
    receipt.validate_for(request)?;
    verify_home(home).await?;
    Ok(receipt)
}

// formal: blocked — Project the actual Wire Home layout. | Wire HomeVolumeMode | Preserve all three source variants as distinct policy inputs. | attachment_upload::attachment_upload_preserves_admission_and_effect_order
pub(super) fn home_mode(mode: HomeVolumeMode) -> AttachmentHomeMode {
    match mode {
        HomeVolumeMode::LegacySnapshot => AttachmentHomeMode::Legacy,
        HomeVolumeMode::NativeVctEmptyV1 => AttachmentHomeMode::Empty,
        HomeVolumeMode::NativeVctFullHomeV2 => AttachmentHomeMode::Full,
    }
}

// formal: blocked — Read the attachment receipt from the original Wire frame. | Wire ResponseFrame | Carry the exact payload from an upload acknowledgement. | attachment_upload::attachment_upload_preserves_admission_and_effect_order
fn attachment_reply(response: ResponseFrame) -> Option<AgentAttachmentReceipt> {
    match response {
        ResponseFrame::UploadAgentAttachment(receipt) => Some(receipt),
        _ => None,
    }
}

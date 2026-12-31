use std::cell::RefCell;
use std::future::ready;

use cma_runtime_wire::agent_attachment::{AgentAttachmentReceipt, AgentAttachmentRequest};
use cma_runtime_wire::home_volume::HomeVolumeMode::{self, *};
use cma_runtime_wire::runtime_failure::WireValueError;
use cma_runtime_wire::runtime_status::RuntimeStatus;
use cma_runtime_wire::wire::{RequestFrame, ResponseFrame};
use cma_runtime_wire::AgentSlot;
use cma_sandbox_adapter::attachment_upload::{
    upload_attachment, AttachmentRuntime, AttachmentUploadRefusal,
};
use serde_json::json;

#[derive(Debug, PartialEq, Eq)]
enum Failure {
    Wire,
    Refused(AttachmentUploadRefusal),
}

impl From<WireValueError> for Failure {
    fn from(_: WireValueError) -> Self {
        Self::Wire
    }
}

#[derive(Clone, Copy)]
enum Reply {
    Exact,
    OtherFrame,
    OtherReceipt,
}

#[tokio::test]
async fn attachment_upload_preserves_admission_and_effect_order() {
    use AttachmentUploadRefusal::*;
    let request = AgentAttachmentRequest {
        sandbox_id: "sandbox".into(),
        runtime_generation: 3,
        boot_id: "a".repeat(32),
        agent_id: AgentSlot::new("agent"),
        attachment_id: format!("att_{}", "b".repeat(64)),
        name: "file.txt".into(),
        media_type: "text/plain".into(),
        size_bytes: 0,
        sha256: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855".into(),
    };
    let receipt = AgentAttachmentReceipt::for_request(&request);
    let valid_home: Option<HomeVolumeMode> = Some(NativeVctFullHomeV2);
    let current = ("sandbox", 3);
    let stale = ("sandbox", 4);
    let other_sandbox = ("other", 3);
    let ready_status = (true, true, true, false);
    let stopped_at_state = &["state"][..];
    let stopped_at_status = &["state", "status"][..];
    let stopped_at_exchange = &["state", "status", "upload"][..];

    for (content, home, state, status, reply, expected, operations) in [
        (
            &[1u8][..],
            valid_home,
            current,
            ready_status,
            Reply::Exact,
            Err(Failure::Wire),
            &[][..],
        ),
        (
            &[],
            None,
            stale,
            ready_status,
            Reply::Exact,
            Err(Failure::Refused(Unsupported)),
            stopped_at_state,
        ),
        (
            &[],
            Some(LegacySnapshot),
            current,
            ready_status,
            Reply::Exact,
            Err(Failure::Refused(Unsupported)),
            stopped_at_state,
        ),
        (
            &[],
            Some(NativeVctEmptyV1),
            current,
            ready_status,
            Reply::Exact,
            Err(Failure::Refused(Unsupported)),
            stopped_at_state,
        ),
        (
            &[],
            valid_home,
            stale,
            ready_status,
            Reply::Exact,
            Err(Failure::Refused(RuntimeChanged)),
            stopped_at_state,
        ),
        (
            &[],
            valid_home,
            other_sandbox,
            ready_status,
            Reply::Exact,
            Err(Failure::Refused(RuntimeChanged)),
            stopped_at_state,
        ),
        (
            &[],
            valid_home,
            current,
            (false, false, false, true),
            Reply::Exact,
            Err(Failure::Refused(Unsupported)),
            stopped_at_status,
        ),
        (
            &[],
            valid_home,
            current,
            (true, false, true, false),
            Reply::Exact,
            Err(Failure::Refused(ProcessChanged)),
            stopped_at_status,
        ),
        (
            &[],
            valid_home,
            current,
            (true, true, false, false),
            Reply::Exact,
            Err(Failure::Refused(ProcessChanged)),
            stopped_at_status,
        ),
        (
            &[],
            valid_home,
            current,
            (true, true, true, true),
            Reply::Exact,
            Err(Failure::Refused(ProcessChanged)),
            stopped_at_status,
        ),
        (
            &[],
            valid_home,
            current,
            ready_status,
            Reply::OtherFrame,
            Err(Failure::Refused(UnexpectedReply)),
            stopped_at_exchange,
        ),
        (
            &[],
            valid_home,
            current,
            ready_status,
            Reply::OtherReceipt,
            Err(Failure::Wire),
            stopped_at_exchange,
        ),
        (
            &[],
            valid_home,
            current,
            ready_status,
            Reply::Exact,
            Ok(()),
            &["state", "status", "upload", "home"][..],
        ),
    ] {
        let calls = RefCell::new(Vec::new());
        let result = upload_attachment(
            &request,
            content.to_vec(),
            async {
                calls.borrow_mut().push("state");
                Ok(AttachmentRuntime {
                    sandbox_id: state.0.into(),
                    generation: state.1,
                    home: home.map(|mode| ("original home", mode)),
                })
            },
            || {
                calls.borrow_mut().push("status");
                let status: RuntimeStatus = serde_json::from_value(json!({
                    "sandbox_id": "sandbox", "generation": 3, "home_identity": "home",
                    "boot_id": if status.1 { "a".repeat(32) } else { "c".repeat(32) },
                    "agent_attachment_upload": status.0, "credential_ready": status.2,
                    "restore_pending": status.3, "installation_ready": true, "agent_processes": 0,
                }))
                .unwrap();
                ready(Ok(status))
            },
            |frame| {
                calls.borrow_mut().push("upload");
                let RequestFrame::UploadAgentAttachment(payload) = frame else {
                    panic!("unexpected request");
                };
                assert_eq!(payload.request, request);
                assert_eq!(payload.content().unwrap(), content);
                let reply = match reply {
                    Reply::Exact => ResponseFrame::UploadAgentAttachment(receipt.clone()),
                    Reply::OtherReceipt => {
                        let mut other = receipt.clone();
                        other.path.push_str(".other");
                        ResponseFrame::UploadAgentAttachment(other)
                    }
                    Reply::OtherFrame => ResponseFrame::CacheSkillArchive {
                        sha256: "other".into(),
                    },
                };
                ready(Ok(reply))
            },
            |captured| {
                calls.borrow_mut().push("home");
                assert_eq!(captured, "original home");
                ready(Ok(()))
            },
            Failure::Refused,
        )
        .await;
        assert_eq!(
            result.map(|returned| assert_eq!(returned, receipt)),
            expected
        );
        assert_eq!(calls.into_inner(), operations);
    }
}

use super::Counts;
use l3::owner_protocol::{TransportOwner, OWNER_HEADER};
use l3::wire::v4::{ControlRequest, ControlResponse, StopAgentReceipt};
use layer3_adapter as l3;
use serde_json::{json, Value};
use std::sync::atomic::Ordering;

pub(super) async fn repair_response(head: &str, bytes: &[u8], counts: &Counts) -> (u16, Value) {
    use l3::wire::{FencedReceipt, RequestFrame, ResponseFrame};
    if let Ok(ControlRequest::StopAgent(stop)) = serde_json::from_slice(bytes) {
        let owner = head.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case(OWNER_HEADER)
                .then(|| TransportOwner::from_header(value.trim()).unwrap())
        });
        let current = counts
            .owners
            .lock()
            .unwrap()
            .get(stop.request.slot.as_str())
            .is_some_and(|state| {
                !state.revoked && state.high_water.is_some() && state.high_water == owner
            });
        if !current {
            return (409, json!({}));
        }
        let receipt = StopAgentReceipt {
            rt_op_id: stop.request.rt_op_id,
            slot: stop.request.slot,
            live_processes: 0,
        };
        {
            let mut durable = counts.close_receipt.lock().unwrap();
            if let Some(previous) = &*durable {
                assert_eq!(previous, &receipt);
            } else {
                *durable = Some(receipt.clone());
            }
        }
        if counts.closes.fetch_add(1, Ordering::SeqCst) == 0
            && counts.hold_first_close.load(Ordering::SeqCst)
        {
            counts.close_received.notify_one();
            counts.close_reply.notified().await;
        }
        return (
            200,
            json!(ControlResponse::StopAgent(FencedReceipt::new(
                stop.authority_fence,
                receipt
            ))),
        );
    }
    let response = match serde_json::from_slice::<RequestFrame>(bytes).unwrap() {
        RequestFrame::Resources => ResponseFrame::Resources(Default::default()),
        RequestFrame::RuntimeStatus(request) => ResponseFrame::RuntimeStatus(l3::RuntimeStatus {
            agent_browser: false,
            agent_filesystem: false,
            agent_attachment_upload: false,
            agent_skill_install: false,
            agent_skill_upgrade: false,
            agent_model_catalog: false,
            exact_github_credential_route: false,
            github_repository_scope: false,
            github_public_only: false,
            sandbox_id: request.sandbox_id,
            generation: request.generation,
            home_identity: request.home_identity,
            boot_id: "a".repeat(32),
            installation_ready: true,
            credential_ready: true,
            restore_pending: false,
            agent_processes: 1,
            owner_watermark: None,
        }),
        other => panic!(
            "unexpected repaired runtime request: {:?}",
            other.operation()
        ),
    };
    (200, json!(response))
}

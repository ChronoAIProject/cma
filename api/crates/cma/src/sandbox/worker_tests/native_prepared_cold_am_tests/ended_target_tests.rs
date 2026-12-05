//! Prepared Ready rejects an ended target Agent even when another bridge is live.
use std::future::Future;
use std::pin::Pin;
use std::process::Command;
use std::sync::atomic::Ordering;
use std::time::Duration;

use layer3_adapter::wire::{RequestFrame, ResponseFrame, WireOperation};
use layer3_adapter::{AdapterError, AgentSlot, PreparedAgentStatusRequest, RuntimeStatusRequest};

use super::assert_zero_side_effects;
use super::fixture::{expected_status_request, run_in_fixture_thread, ColdAmEnv};

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI disposable replica set"]
fn native_prepared_ready_rejects_ended_target_with_another_live_bridge() {
    run_in_fixture_thread(
        "prepared-ready-ended-target",
        run_rejects_ended_target_with_another_live_bridge,
    );
}

fn run_rejects_ended_target_with_another_live_bridge() -> Pin<Box<dyn Future<Output = ()> + Send>> {
    Box::pin(async {
        let env = Box::pin(ColdAmEnv::start()).await;
        let (ready_record, open_receipt, ready_doc) = Box::pin(env.prepare_to_ready()).await;
        let sandbox_id = ready_record.id.as_str().to_owned();
        let ready_rev = ready_doc.get_i64("revision").unwrap();
        let runtime = ready_record.runtime.as_ref().unwrap();
        let boot_id = runtime.boot_id.as_deref().unwrap().to_owned();
        let home_identity = ready_record
            .home
            .as_ref()
            .unwrap()
            .attachment()
            .unwrap()
            .identity()
            .unwrap();
        let workspace_id = ready_record.workspaces[0].id.to_string();
        let target_slot = AgentSlot::new(ready_record.workspaces[0].agents[0].id.as_str());

        let rt_status_before = env
            .am_a
            .proxy
            .telemetry
            .runtime_status_calls
            .load(Ordering::SeqCst);
        let (a_reached, a_release) = env.am_a.proxy.arm_before_status();
        env.make_due(&sandbox_id).await;
        let claim_a = env.claim_ready(&env.am_a, &sandbox_id).await;
        let fence_a = claim_a.claim_fence();
        let mut a_future = Box::pin(env.am_a.worker.run_claim(&env.am_a.store, claim_a));

        tokio::select! {
            res = &mut a_future => panic!("AM A finished before request barrier: {res:?}"),
            _ = a_reached => {}
        }
        assert!(
            env.am_a
                .proxy
                .telemetry
                .runtime_status_calls
                .load(Ordering::SeqCst)
                > rt_status_before,
            "AM A must pass real RuntimeStatus preflight before PreparedAgentStatus"
        );
        {
            let reqs = env.am_a.proxy.telemetry.status_requests.lock().unwrap();
            assert_eq!(reqs.len(), 1);
            assert_eq!(
                reqs[0],
                expected_status_request(&ready_record, &open_receipt.rt_op_id, fence_a)
            );
        }

        // Open a fixture-only survivor in the same live supervisor & workspace directly against layer4-runtime.
        let proc = env.runtime_process();
        let survivor_slot = AgentSlot::new("agt_survivor_live");
        let survivor_op = "b".repeat(64);
        let mut survivor_req = env
            .am_a
            .proxy
            .telemetry
            .open_requests
            .lock()
            .unwrap()
            .last()
            .cloned()
            .expect("target OpenAgentCompleteRequest must be captured");
        survivor_req.authority_fence = fence_a;
        survivor_req.provenance.as_mut().unwrap().originating_fence = 1;
        survivor_req.request.rt_op_id = survivor_op.clone();
        survivor_req.request.resources.agent_id = survivor_slot.clone();
        survivor_req.request.resources.worktree.name = "wt-survivor".into();
        survivor_req.request.resources.symlinks.clear();
        for value in survivor_req.request.launch.env.values_mut() {
            *value = value.replace(target_slot.as_str(), survivor_slot.as_str());
        }
        let survivor_resp = proc.raw_open_agent_complete(&survivor_req).await;
        let survivor_conv = survivor_resp.receipt.conversation_id.clone();

        // Terminate only the target bridge process and wait for layer4-runtime to reap it.
        let target_pid = proc.slot_codex_pid(target_slot.as_str());
        let survivor_pid = proc.slot_codex_pid(survivor_slot.as_str());
        assert_ne!(target_pid, survivor_pid);
        assert!(
            Command::new("/bin/kill")
                .args(["-9", &target_pid.to_string()])
                .status()
                .unwrap()
                .success(),
            "SIGKILL target codex-acp pid {target_pid}"
        );

        let rt_req = RequestFrame::RuntimeStatus(RuntimeStatusRequest {
            sandbox_id: sandbox_id.clone(),
            generation: 1,
            home_identity: home_identity.clone(),
        });
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let ResponseFrame::RuntimeStatus(st) = proc.raw_control(&rt_req).await else {
                panic!("expected raw RuntimeStatus");
            };
            assert_eq!(st.boot_id, boot_id);
            assert!(st.installation_ready);
            assert!(!st.credential_ready);
            if st.agent_processes == 1 && !pid_alive(target_pid) {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for target bridge reap (agent_processes={})",
                st.agent_processes
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(pid_alive(survivor_pid), "survivor bridge must remain live");

        // Release A's held PreparedAgentStatus(target) -> prepared_agent_not_live -> Ready -> Retiring.
        let _ = a_release.send(());
        a_future.await.unwrap();

        let resps = env
            .am_a
            .proxy
            .telemetry
            .status_responses
            .lock()
            .unwrap()
            .clone();
        assert_eq!(resps.len(), 1);
        let ResponseFrame::Failure(failure) = &resps[0] else {
            panic!(
                "expected WireFailure prepared_agent_not_live, got {:?}",
                resps[0]
            );
        };
        assert_eq!(failure.operation, WireOperation::PreparedAgentStatus);
        assert_eq!(failure.code, "prepared_agent_not_live");
        assert!(!failure.retryable);

        let reqs = env
            .am_a
            .proxy
            .telemetry
            .status_requests
            .lock()
            .unwrap()
            .clone();
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].slot, target_slot);

        let adapter_results = env.am_a.adapter.status_results.lock().unwrap().clone();
        assert_eq!(adapter_results.len(), 1);
        assert!(
            matches!(&adapter_results[0], Err(AdapterError::Rejected(msg)) if msg.starts_with("prepared_agent_not_live:")),
            "expected Rejected(prepared_agent_not_live), got {:?}",
            adapter_results[0]
        );

        let final_doc = env.majority_doc(&sandbox_id).await;
        assert_eq!(final_doc.get_str("state").unwrap(), "retiring");
        assert_eq!(final_doc.get_i64("revision").unwrap(), ready_rev + 1);
        assert_eq!(
            final_doc
                .get_document("lease_token")
                .unwrap()
                .get_i64("fence")
                .unwrap(),
            fence_a as i64
        );
        assert_zero_side_effects(&env, &env.am_a, 1);

        // Survivor remains live after A completes.
        let ResponseFrame::RuntimeStatus(post_rt) = proc.raw_control(&rt_req).await else {
            panic!("expected post-completion raw RuntimeStatus");
        };
        assert_eq!(post_rt.boot_id, boot_id);
        assert_eq!(post_rt.agent_processes, 1);
        assert!(pid_alive(survivor_pid));
        let survivor_status_req = PreparedAgentStatusRequest {
            sandbox_id: sandbox_id.clone(),
            generation: 1,
            home_identity: home_identity.clone(),
            boot_id: boot_id.clone(),
            workspace_id: workspace_id.clone(),
            slot: survivor_slot.clone(),
            open_rt_op_id: survivor_op.clone(),
            conversation_id: survivor_conv.clone(),
            authority_fence: fence_a,
        };
        let survivor_status = proc
            .raw_control(&RequestFrame::PreparedAgentStatus(
                survivor_status_req.clone(),
            ))
            .await;
        let ResponseFrame::PreparedAgentStatus(survivor_reply) = survivor_status else {
            panic!("survivor must still validate live after A finishes, got {survivor_status:?}");
        };
        survivor_reply.validate_for(&survivor_status_req).unwrap();

        eprintln!(
            "native_prepared_ready_rejects_ended_target_with_another_live_bridge sandbox_id={sandbox_id} fA={fence_a} wire_code={} state=retiring rev={}->{} survivor_live=true",
            failure.code,
            ready_rev,
            ready_rev + 1
        );
        env.cleanup().await;
    })
}

fn pid_alive(pid: i32) -> bool {
    assert!(pid > 0, "expected a positive process ID");
    // Signal zero only checks whether the PID exists and is accessible.
    if unsafe { libc::kill(pid, 0) } == 0 {
        return true;
    }
    let error = std::io::Error::last_os_error();
    assert_eq!(
        error.raw_os_error(),
        Some(libc::ESRCH),
        "could not check whether process {pid} is alive: {error}"
    );
    false
}

#[test]
fn process_probe_distinguishes_live_and_missing_pids() {
    assert!(pid_alive(i32::try_from(std::process::id()).unwrap()));
    // This PID is above the possible process ID range on Darwin and Linux.
    assert!(!pid_alive(i32::MAX));
}

#[test]
#[should_panic(expected = "expected a positive process ID")]
fn process_probe_rejects_process_group_ids() {
    pid_alive(0);
}

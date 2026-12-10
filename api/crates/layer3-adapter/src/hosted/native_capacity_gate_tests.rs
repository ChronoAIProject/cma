use super::*;

#[tokio::test]
async fn ambiguous_second_owned_pod_refuses_ephemeral_and_reused_open_with_zero_deliveries() {
    use crate::hosted::HostedMutationReceipt;

    let fixture = Fixture::start(Mode::Persistent, NativeRuntimeTransport::KubernetesExec).await;
    fixture
        .transport
        .bind_native_runtime(&handle(), "sandbox-one", &"a".repeat(64))
        .await
        .unwrap();
    assert!(matches!(
        fixture
            .transport
            .exchange(&handle(), RequestFrame::Resources)
            .await
            .unwrap(),
        ResponseFrame::Resources(_)
    ));

    // Arm 1: Ephemeral OpenComplete transitions from 1 -> 2 owned Pods while
    // queued at admission wait (original Pod stays Ready with identical UID).
    fixture
        .state
        .hold_open_response
        .store(true, Ordering::SeqCst);
    let mut active_opens = tokio::task::JoinSet::new();
    for index in 0..12 {
        let transport = fixture.transport.clone();
        let mutation = open_mutation_for(&format!("agent-ok-{index}"), &format!("{index:064x}"));
        active_opens.spawn(async move { transport.exchange_mutation(&handle(), &mutation).await });
    }
    tokio::time::timeout(Duration::from_secs(3), async {
        while fixture
            .state
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|req| req.contains(crate::wire::v4::OPEN_AGENT_COMPLETE_PATH))
            .count()
            < 12
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("12 ordinary Opens reached wire before flipping duplicate owned Pod");
    // One Open reuses the Control session warmed above; the other 11 are ephemeral.
    // Together they fill the 12 ordinary sessions left above the 4-session reserve.
    assert_eq!(fixture.transport.native_sessions.ephemeral_count(), 11);
    assert_eq!(fixture.transport.native_sessions.ordinary_in_use(), 12);

    let ambiguous_open_op = "f".repeat(64);
    let queued_open = tokio::spawn({
        let transport = fixture.transport.clone();
        let mutation = open_mutation_for("agent-ambiguous", &ambiguous_open_op);
        async move { transport.exchange_mutation(&handle(), &mutation).await }
    });
    tokio::time::timeout(Duration::from_secs(2), async {
        while fixture.transport.native_sessions.waiting_ephemeral() != 1 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("13th Open entered admission wait after initial 1-Pod observation");

    fixture.state.wrong_owner.store(true, Ordering::SeqCst);
    fixture
        .state
        .hold_open_response
        .store(false, Ordering::SeqCst);
    while let Some(result) = active_opens.join_next().await {
        assert!(matches!(
            result.unwrap().unwrap(),
            HostedMutationReceipt::OpenComplete(_)
        ));
    }
    let open_err = tokio::time::timeout(Duration::from_secs(3), queued_open)
        .await
        .expect("queued Open terminated after admission wait")
        .unwrap()
        .expect_err("unowned Pod must refuse queued ephemeral Open before send");
    assert!(
        matches!(open_err, AdapterError::Unavailable(ref detail) if detail.contains("no owned Pod")),
        "unexpected error for unowned Pod on ephemeral Open: {open_err:?}"
    );
    assert_eq!(
        fixture
            .state
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|req| req.contains(&ambiguous_open_op) || req.contains("agent-ambiguous"))
            .count(),
        0,
        "unowned ephemeral Open must deliver zero runtime mutations"
    );
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 32);
    assert_eq!(fixture.transport.native_sessions.ephemeral_count(), 0);

    // Arm 2: Reused pooled mutation loses Pod ownership during checkout wait
    // while the originally bound Pod stays Ready with identical UID.
    fixture.state.wrong_owner.store(false, Ordering::SeqCst);
    assert!(matches!(
        fixture
            .transport
            .exchange(&handle(), RequestFrame::Resources)
            .await
            .unwrap(),
        ResponseFrame::Resources(_)
    ));
    let endpoint = fixture.endpoint().await;
    let slot = fixture.transport.native_slot(&endpoint).await.unwrap();
    let controls_before = fixture
        .state
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|req| req.starts_with("POST /runtime/control "))
        .count();
    fixture.state.hold_response.store(true, Ordering::SeqCst);
    let active_control = tokio::spawn({
        let transport = fixture.transport.clone();
        async move { transport.exchange(&handle(), RequestFrame::Resources).await }
    });
    tokio::time::timeout(Duration::from_secs(2), async {
        while fixture
            .state
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|req| req.starts_with("POST /runtime/control "))
            .count()
            <= controls_before
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("active Control call reached wire on cached connection");

    let stop_request = close_lane::close_request(7, "sandbox-one");
    let (_, stop_op_id, _) = stop_request.authority();
    let stop_op_id = stop_op_id.to_owned();
    let queued_stop = tokio::spawn({
        let transport = fixture.transport.clone();
        async move { transport.exchange_mutation(&handle(), &stop_request).await }
    });
    tokio::time::timeout(Duration::from_secs(2), async {
        while Arc::strong_count(&slot) < 5 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("pooled mutation queued behind busy cached Control connection");

    fixture.state.wrong_owner.store(true, Ordering::SeqCst);
    drop(slot);
    fixture.state.hold_response.store(false, Ordering::SeqCst);
    assert!(matches!(
        active_control.await.unwrap().unwrap(),
        ResponseFrame::Resources(_)
    ));
    let reused_err = tokio::time::timeout(Duration::from_secs(3), queued_stop)
        .await
        .expect("queued pooled mutation terminated after checkout wait")
        .unwrap()
        .expect_err("unowned Pod must refuse reused pooled mutation before send");
    assert!(
        matches!(reused_err, AdapterError::Unavailable(ref detail) if detail.contains("no owned Pod")),
        "unexpected error for unowned Pod on reused pooled mutation: {reused_err:?}"
    );
    assert_eq!(
        fixture
            .state
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|req| req.contains(&stop_op_id))
            .count(),
        0,
        "ambiguous reused pooled mutation must deliver zero runtime mutations"
    );
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 32);

    fixture.transport.retire(&handle()).await.unwrap();
    fixture.drained().await;
    wait_physical_sessions_drained(&fixture).await;
}

fn assert_single_ordinary_winner(
    first: crate::Result<Arc<native_pool::NativeHttpSlot>>,
    second: crate::Result<Arc<native_pool::NativeHttpSlot>>,
) -> Arc<native_pool::NativeHttpSlot> {
    match (first, second) {
        (Ok(winner), Err(err)) | (Err(err), Ok(winner)) => {
            assert!(
                matches!(
                    err,
                    AdapterError::RuntimeCapacity(ref failure)
                        if failure.reason == RuntimeCapacityReason::NativeHttpSessions
                            && failure.class == RuntimeWorkloadClass::Ordinary
                ),
                "expected typed Ordinary NativeHttpSessions refusal for losing racer, got {err:?}"
            );
            winner
        }
        (Ok(_), Ok(_)) => panic!("both independent pools admitted a 12th/13th ordinary slot"),
        (Err(first), Err(second)) => {
            panic!(
                "neither independent pool admitted the 12th ordinary slot: {first:?} / {second:?}"
            )
        }
    }
}

async fn bind_on_transport(
    fixture: &Fixture,
    transport: &ProviderHostedControlTransport,
    name: &str,
    sandbox_id: &str,
) -> RuntimeHandle {
    let RuntimeDiscovery::AgentSandbox(client) = &fixture.transport.client else {
        unreachable!()
    };
    let handle = RuntimeHandle::new(format!("agent-sandbox:{name}:{}", sandbox_uid(name)));
    fixture
        .state
        .runtimes
        .lock()
        .unwrap()
        .insert(name.to_owned(), client.control_token(name));
    transport
        .bind_native_runtime(&handle, sandbox_id, &"a".repeat(64))
        .await
        .unwrap();
    handle
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_pools_racing_for_twelfth_ordinary_slot_preserve_four_session_ownership_reserve()
{
    use crate::owner_protocol::{test_support::TestAuthority, TransportAuthority};
    use native_pool::NativeHttpLane::{Control, Ownership, Status};

    let fixture = Fixture::start(Mode::Persistent, NativeRuntimeTransport::KubernetesExec).await;
    let RuntimeDiscovery::AgentSandbox(client) = &fixture.transport.client else {
        unreachable!()
    };
    // Build an independent second pool (same pattern as `native_status.rs`
    // isolated boot probes) with its own `TransportState` mutex sharing the
    // live transport's `Arc<PhysicalSessionGate>`.
    let mut probe = ProviderHostedControlTransport::for_agent_sandbox_with_transport(
        client.as_ref().clone(),
        NativeRuntimeTransport::KubernetesExec,
    )
    .unwrap();
    probe.native_sessions = fixture.transport.native_sessions.clone();
    let probe = Arc::new(probe);
    assert!(!Arc::ptr_eq(&fixture.transport.state, &probe.state));
    assert!(Arc::ptr_eq(
        &fixture.transport.native_sessions,
        &probe.native_sessions
    ));

    // Warm one idle pooled Control slot on the live transport and one idle
    // pooled Status slot on the isolated probe transport before saturating 11
    // ordinary sessions so both idle-reuse and new-slot races are exercised.
    let reuse_a_rt = bind_distinct_runtime(&fixture, "race-reuse-a", "sandbox-race-reuse-a").await;
    let ep_reuse_a = fixture.transport.endpoint(&reuse_a_rt).await.unwrap();
    assert!(matches!(
        fixture
            .transport
            .control(&ep_reuse_a, &RequestFrame::Resources)
            .await
            .unwrap(),
        ResponseFrame::Resources(_)
    ));

    let reuse_b_rt =
        bind_on_transport(&fixture, &probe, "race-reuse-b", "sandbox-race-reuse-b").await;
    let ep_reuse_b = probe.endpoint(&reuse_b_rt).await.unwrap();
    let status_body = serde_json::to_vec(&RequestFrame::Resources).unwrap();
    probe
        .native_http_for(
            &ep_reuse_b,
            http::Method::POST,
            ep_reuse_b.control().unwrap(),
            status_body,
            8192,
            (Status, RuntimeWorkloadClass::Ordinary),
        )
        .await
        .unwrap()
        .recycle()
        .await
        .unwrap();

    // Hold 11 live ordinary sessions on the live pool.
    let controls_before = fixture
        .state
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|req| req.starts_with("POST /runtime/control "))
        .count();
    fixture.state.hold_response.store(true, Ordering::SeqCst);
    let mut held_handles = Vec::new();
    let mut held_tasks = tokio::task::JoinSet::new();
    for index in 0..11 {
        let rt = bind_distinct_runtime(
            &fixture,
            &format!("race-held-{index}"),
            &format!("sandbox-race-held-{index}"),
        )
        .await;
        let ep = fixture.transport.endpoint(&rt).await.unwrap();
        let transport = fixture.transport.clone();
        held_tasks.spawn(async move { transport.control(&ep, &RequestFrame::Resources).await });
        held_handles.push(rt);
    }
    tokio::time::timeout(Duration::from_secs(3), async {
        while fixture
            .state
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|req| req.starts_with("POST /runtime/control "))
            .count()
            < controls_before + 11
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("11 live ordinary sessions reached the fixture");
    assert_eq!(fixture.transport.native_sessions.ordinary_in_use(), 11);
    assert_eq!(fixture.transport.state.lock().await.native_http.len(), 12);
    assert_eq!(probe.state.lock().await.native_http.len(), 1);

    // Arm 1: Idle pooled reuse vs Idle pooled reuse across both independent pools.
    for _ in 0..8 {
        let barrier = Arc::new(tokio::sync::Barrier::new(2));
        let task_a = tokio::spawn({
            let transport = fixture.transport.clone();
            let endpoint = ep_reuse_a.clone();
            let barrier = barrier.clone();
            async move {
                barrier.wait().await;
                transport.native_slot_for(&endpoint, Control).await
            }
        });
        let task_b = tokio::spawn({
            let transport = probe.clone();
            let endpoint = ep_reuse_b.clone();
            let barrier = barrier.clone();
            async move {
                barrier.wait().await;
                transport.native_slot_for(&endpoint, Status).await
            }
        });
        let winner = assert_single_ordinary_winner(task_a.await.unwrap(), task_b.await.unwrap());
        assert_eq!(fixture.transport.native_sessions.ordinary_in_use(), 12);
        assert_eq!(fixture.transport.native_sessions.peak_ordinary_in_use(), 12);
        drop(winner);
        assert_eq!(fixture.transport.native_sessions.ordinary_in_use(), 11);
    }

    // Arm 2: Idle pooled reuse on live pool vs New pooled creation on isolated probe pool.
    for round in 0..8 {
        let rt_new_b = bind_on_transport(
            &fixture,
            &probe,
            &format!("race-mix-b-{round}"),
            &format!("sandbox-race-mix-b-{round}"),
        )
        .await;
        let ep_new_b = probe.endpoint(&rt_new_b).await.unwrap();
        let barrier = Arc::new(tokio::sync::Barrier::new(2));
        let task_a = tokio::spawn({
            let transport = fixture.transport.clone();
            let endpoint = ep_reuse_a.clone();
            let barrier = barrier.clone();
            async move {
                barrier.wait().await;
                transport.native_slot_for(&endpoint, Control).await
            }
        });
        let task_b = tokio::spawn({
            let transport = probe.clone();
            let endpoint = ep_new_b.clone();
            let barrier = barrier.clone();
            async move {
                barrier.wait().await;
                transport.native_slot_for(&endpoint, Status).await
            }
        });
        let winner = assert_single_ordinary_winner(task_a.await.unwrap(), task_b.await.unwrap());
        assert_eq!(fixture.transport.native_sessions.ordinary_in_use(), 12);
        assert_eq!(fixture.transport.native_sessions.peak_ordinary_in_use(), 12);
        drop(winner);
        probe.retire(&rt_new_b).await.unwrap();
        assert_eq!(fixture.transport.native_sessions.ordinary_in_use(), 11);
    }

    // Arm 3: New pooled creation vs New pooled creation across both independent
    // pools; on the final round keep the 12th ordinary winner held and prove
    // all 4 Ownership slots remain available and complete live exchanges.
    for round in 0..8 {
        let rt_new_a = bind_distinct_runtime(
            &fixture,
            &format!("race-new-a-{round}"),
            &format!("sandbox-race-new-a-{round}"),
        )
        .await;
        let ep_new_a = fixture.transport.endpoint(&rt_new_a).await.unwrap();
        let rt_new_b = bind_on_transport(
            &fixture,
            &probe,
            &format!("race-new-b-{round}"),
            &format!("sandbox-race-new-b-{round}"),
        )
        .await;
        let ep_new_b = probe.endpoint(&rt_new_b).await.unwrap();
        let barrier = Arc::new(tokio::sync::Barrier::new(2));
        let task_a = tokio::spawn({
            let transport = fixture.transport.clone();
            let endpoint = ep_new_a.clone();
            let barrier = barrier.clone();
            async move {
                barrier.wait().await;
                transport.native_slot_for(&endpoint, Control).await
            }
        });
        let task_b = tokio::spawn({
            let transport = probe.clone();
            let endpoint = ep_new_b.clone();
            let barrier = barrier.clone();
            async move {
                barrier.wait().await;
                transport.native_slot_for(&endpoint, Status).await
            }
        });
        let winner = assert_single_ordinary_winner(task_a.await.unwrap(), task_b.await.unwrap());
        assert_eq!(fixture.transport.native_sessions.ordinary_in_use(), 12);
        assert_eq!(fixture.transport.native_sessions.peak_ordinary_in_use(), 12);
        if round == 7 {
            let mut ownership_responses = Vec::new();
            for (index, class) in [
                RuntimeWorkloadClass::Continuity,
                RuntimeWorkloadClass::Control,
                RuntimeWorkloadClass::Continuity,
                RuntimeWorkloadClass::Control,
            ]
            .into_iter()
            .enumerate()
            {
                let ep = fixture
                    .transport
                    .endpoint(&held_handles[index])
                    .await
                    .unwrap();
                let response = tokio::time::timeout(
                    Duration::from_secs(3),
                    class.scope(fixture.transport.native_http_for(
                        &ep,
                        http::Method::POST,
                        ep.control()
                            .unwrap()
                            .join("/runtime/agents/agent-1/manager-ownership/challenge")
                            .unwrap(),
                        serde_json::to_vec(&TestAuthority::new(7).owner()).unwrap(),
                        8192,
                        (Ownership, RuntimeWorkloadClass::Ordinary),
                    )),
                )
                .await
                .expect("all 4 Ownership reserve slots must remain available while 12 ordinary slots stay busy")
                .unwrap();
                assert!(response.status.is_success());
                ownership_responses.push(response);
            }
            assert_eq!(fixture.transport.native_sessions.allocated_count(), 16);
            assert_eq!(fixture.transport.native_sessions.peak_ordinary_in_use(), 12);
            assert!(
                fixture.transport.native_sessions.peak_allocated()
                    <= native_pool::MAX_HTTP_SESSIONS
            );
            assert!(
                fixture.state.peak_active.load(Ordering::SeqCst) <= native_pool::MAX_HTTP_SESSIONS
            );
            assert!(held_tasks.try_join_next().is_none());
            for response in ownership_responses {
                response.recycle().await.unwrap();
            }
        }
        drop(winner);
        fixture.transport.retire(&rt_new_a).await.unwrap();
        probe.retire(&rt_new_b).await.unwrap();
        assert_eq!(fixture.transport.native_sessions.ordinary_in_use(), 11);
    }

    fixture.state.hold_response.store(false, Ordering::SeqCst);
    while let Some(result) = held_tasks.join_next().await {
        assert!(matches!(
            result.unwrap().unwrap(),
            ResponseFrame::Resources(_)
        ));
    }
    for rt in held_handles {
        fixture.transport.retire(&rt).await.unwrap();
    }
    fixture.transport.retire(&reuse_a_rt).await.unwrap();
    probe.retire(&reuse_b_rt).await.unwrap();
    drop(probe);
    fixture.drained().await;
    wait_physical_sessions_drained(&fixture).await;
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 32);
    assert_eq!(fixture.transport.native_sessions.peak_ordinary_in_use(), 12);
}

#[tokio::test]
async fn ephemeral_open_holds_physical_slot_until_stream_teardown_completes() {
    use crate::hosted::HostedMutationReceipt;

    let fixture = Fixture::start(Mode::Persistent, NativeRuntimeTransport::KubernetesExec).await;
    fixture
        .transport
        .bind_native_runtime(&handle(), "sandbox-one", &"a".repeat(64))
        .await
        .unwrap();

    // Hold 11 ordinary pooled connections + 1 ordinary ephemeral one-shot Open
    // to saturate the 12-session ordinary allowance.
    fixture.state.hold_response.store(true, Ordering::SeqCst);
    fixture
        .state
        .hold_open_response
        .store(true, Ordering::SeqCst);
    let mut pooled_handles = Vec::new();
    let mut pooled_tasks = tokio::task::JoinSet::new();
    for index in 0..11 {
        let rt = bind_distinct_runtime(
            &fixture,
            &format!("eph-td-ord-{index}"),
            &format!("sandbox-eph-td-ord-{index}"),
        )
        .await;
        let ep = fixture.transport.endpoint(&rt).await.unwrap();
        let transport = fixture.transport.clone();
        pooled_tasks.spawn(async move { transport.control(&ep, &RequestFrame::Resources).await });
        pooled_handles.push(rt);
    }
    tokio::time::timeout(Duration::from_secs(3), async {
        while fixture.state.active.load(Ordering::SeqCst) < 11 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("11 ordinary pooled connections reached the fixture");

    let first_op = "1".repeat(64);
    let first_open = tokio::spawn({
        let transport = fixture.transport.clone();
        let mutation = open_mutation_for("agent-teardown-1", &first_op);
        async move { transport.exchange_mutation(&handle(), &mutation).await }
    });
    tokio::time::timeout(Duration::from_secs(3), async {
        while fixture.state.active.load(Ordering::SeqCst) < 12
            || fixture
                .state
                .requests
                .lock()
                .unwrap()
                .iter()
                .filter(|req| req.contains(&first_op))
                .count()
                == 0
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("12th ordinary ephemeral Open reached the fixture");
    assert_eq!(fixture.transport.native_sessions.ephemeral_count(), 1);
    assert_eq!(fixture.transport.native_sessions.allocated_count(), 12);

    // Arm teardown barrier BEFORE cancelling the ephemeral Open; PhysicalSlot
    // must remain occupied until the underlying K8s exec driver actually exits.
    let RuntimeDiscovery::AgentSandbox(client) = &fixture.transport.client else {
        unreachable!()
    };
    let teardown = client.arm_next_stream_teardown_barrier();
    let opened_before = fixture.state.opened.load(Ordering::SeqCst);

    first_open.abort();
    assert!(first_open.await.unwrap_err().is_cancelled());
    tokio::time::timeout(Duration::from_secs(2), teardown.entered)
        .await
        .expect("cancelled ephemeral Open entered RuntimeStream teardown barrier")
        .unwrap();
    assert_eq!(fixture.transport.native_sessions.ephemeral_count(), 1);
    assert_eq!(fixture.transport.native_sessions.allocated_count(), 12);
    assert_eq!(fixture.state.active.load(Ordering::SeqCst), 12);

    // A replacement ordinary Open must wait until teardown finishes rather than
    // opening a 13th ordinary connection while the cancelled stream tears down.
    let second_op = "2".repeat(64);
    let second_open = tokio::spawn({
        let transport = fixture.transport.clone();
        let mutation = open_mutation_for("agent-teardown-2", &second_op);
        async move { transport.exchange_mutation(&handle(), &mutation).await }
    });
    tokio::time::timeout(Duration::from_secs(2), async {
        while fixture.transport.native_sessions.waiting_ephemeral() != 1 {
            assert!(
                !second_open.is_finished(),
                "replacement Open finished before cancelled ephemeral teardown completed"
            );
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("replacement Open waited on PhysicalSessionGate during ephemeral teardown");
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert!(!second_open.is_finished());
    assert_eq!(fixture.transport.native_sessions.ephemeral_count(), 1);
    assert_eq!(fixture.state.active.load(Ordering::SeqCst), 12);
    assert_eq!(fixture.state.peak_active.load(Ordering::SeqCst), 12);
    assert_eq!(
        fixture.state.opened.load(Ordering::SeqCst),
        opened_before,
        "replacement Open must not open a K8s stream while cancelled ephemeral teardown is pending"
    );

    // Release teardown: the replacement Open must now acquire the freed 12th
    // ordinary slot and reach the fixture while the 11 pooled calls remain held.
    teardown.release.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        while fixture.state.opened.load(Ordering::SeqCst) < opened_before + 1
            || fixture
                .state
                .requests
                .lock()
                .unwrap()
                .iter()
                .filter(|req| req.contains(&second_op))
                .count()
                == 0
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("replacement Open reached the fixture after ephemeral teardown finished");
    assert_eq!(
        fixture.state.opened.load(Ordering::SeqCst),
        opened_before + 1
    );
    assert!(fixture.state.peak_active.load(Ordering::SeqCst) <= 12);
    assert_eq!(fixture.transport.native_sessions.waiting_ephemeral(), 0);

    // Release held responses and verify both the replacement Open and the 11
    // pooled calls complete cleanly.
    fixture
        .state
        .hold_open_response
        .store(false, Ordering::SeqCst);
    fixture.state.hold_response.store(false, Ordering::SeqCst);
    let HostedMutationReceipt::OpenComplete(receipt) =
        tokio::time::timeout(Duration::from_secs(3), second_open)
            .await
            .expect("replacement Open completed after ephemeral teardown finished")
            .unwrap()
            .unwrap()
    else {
        panic!("expected OpenComplete receipt");
    };
    assert_eq!(receipt.receipt.rt_op_id, second_op);
    assert_eq!(
        fixture.state.opened.load(Ordering::SeqCst),
        opened_before + 1
    );
    assert!(fixture.state.peak_active.load(Ordering::SeqCst) <= 12);
    assert_eq!(fixture.transport.native_sessions.ephemeral_count(), 0);
    assert_eq!(fixture.transport.native_sessions.waiting_ephemeral(), 0);

    while let Some(result) = pooled_tasks.join_next().await {
        assert!(matches!(
            result.unwrap().unwrap(),
            ResponseFrame::Resources(_)
        ));
    }
    for rt in pooled_handles {
        fixture.transport.retire(&rt).await.unwrap();
    }
    fixture.transport.retire(&handle()).await.unwrap();
    fixture.drained().await;
    wait_physical_sessions_drained(&fixture).await;
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 32);
}

#[tokio::test]
async fn closing_ordinary_pooled_connection_stays_charged_until_teardown_joins_preserving_ownership_reserve(
) {
    use crate::owner_protocol::{test_support::TestAuthority, TransportAuthority};
    use native_pool::NativeHttpLane::Ownership;

    let fixture = Fixture::start(Mode::Persistent, NativeRuntimeTransport::KubernetesExec).await;

    // Open 12 ordinary pooled connections on distinct keys and hold all 12 live
    // on the wire so the ordinary 12-session allowance is saturated.
    fixture.state.hold_response.store(true, Ordering::SeqCst);
    let mut held_handles = Vec::new();
    let mut held_tasks = tokio::task::JoinSet::new();
    let mut twelfth = None;
    for index in 0..12 {
        let rt = bind_distinct_runtime(
            &fixture,
            &format!("pooled-td-ord-{index}"),
            &format!("sandbox-pooled-td-ord-{index}"),
        )
        .await;
        let ep = fixture.transport.endpoint(&rt).await.unwrap();
        let transport = fixture.transport.clone();
        let task = async move { transport.control(&ep, &RequestFrame::Resources).await };
        if index == 11 {
            twelfth = Some(tokio::spawn(task));
        } else {
            held_tasks.spawn(task);
        }
        held_handles.push(rt);
    }
    let twelfth = twelfth.unwrap();
    let different_key_rt =
        bind_distinct_runtime(&fixture, "pooled-td-ord-12", "sandbox-pooled-td-ord-12").await;
    let different_key_ep = fixture.transport.endpoint(&different_key_rt).await.unwrap();

    tokio::time::timeout(Duration::from_secs(3), async {
        while fixture.state.active.load(Ordering::SeqCst) < 12
            || fixture
                .state
                .requests
                .lock()
                .unwrap()
                .iter()
                .filter(|req| req.starts_with("POST /runtime/control "))
                .count()
                < 12
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("12 ordinary pooled connections reached the wire");
    assert_eq!(fixture.state.active.load(Ordering::SeqCst), 12);
    assert_eq!(fixture.transport.state.lock().await.native_http.len(), 12);
    assert_eq!(fixture.transport.native_sessions.allocated_count(), 12);
    assert_eq!(fixture.transport.native_sessions.ordinary_in_use(), 12);

    // Arm the teardown barrier BEFORE cancelling the 12th ordinary pooled call.
    // Once checkout releases, the closing pooled slot MUST remain charged
    // against the 12-ordinary limit until the K8s teardown task actually joins.
    let RuntimeDiscovery::AgentSandbox(client) = &fixture.transport.client else {
        unreachable!()
    };
    let teardown = client.arm_next_stream_teardown_barrier();
    let opened_before = fixture.state.opened.load(Ordering::SeqCst);
    assert_eq!(opened_before, 12);

    twelfth.abort();
    assert!(twelfth.await.unwrap_err().is_cancelled());
    tokio::time::timeout(Duration::from_secs(2), teardown.entered)
        .await
        .expect("cancelled 12th ordinary pooled connection entered K8s teardown barrier")
        .unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while fixture
            .transport
            .state
            .lock()
            .await
            .native_http
            .values()
            .all(native_pool::busy_slot)
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("cancelled 12th ordinary pooled slot released checkout while teardown stayed held");
    assert_eq!(fixture.transport.state.lock().await.native_http.len(), 12);
    assert_eq!(fixture.transport.native_sessions.allocated_count(), 12);
    assert_eq!(
        fixture.transport.native_sessions.closing_pooled_streams(),
        1
    );
    assert_eq!(fixture.state.active.load(Ordering::SeqCst), 12);

    // A different-key ordinary call must stay off the wire while all 12
    // ordinary connections remain live (11 active + 1 tearing down).
    let waiting_ordinary = tokio::spawn({
        let transport = fixture.transport.clone();
        let ep = different_key_ep.clone();
        async move { transport.control(&ep, &RequestFrame::Resources).await }
    });
    tokio::time::timeout(Duration::from_secs(2), async {
        while fixture.transport.native_sessions.waiting_pooled_exiting() != 1 {
            assert!(
                !waiting_ordinary.is_finished(),
                "different-key ordinary call finished before closing pooled K8s teardown joined"
            );
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("different-key ordinary call waited on PhysicalSessionGate during pooled teardown");
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert!(!waiting_ordinary.is_finished());
    assert_eq!(fixture.state.active.load(Ordering::SeqCst), 12);
    assert_eq!(fixture.state.peak_active.load(Ordering::SeqCst), 12);
    assert_eq!(
        fixture.state.opened.load(Ordering::SeqCst),
        opened_before,
        "different-key ordinary call must not open a 13th K8s connection during teardown"
    );
    assert_eq!(fixture.transport.native_sessions.allocated_count(), 12);
    assert_eq!(fixture.transport.state.lock().await.native_http.len(), 12);

    // Simultaneously, while the 12th ordinary connection stays held at the
    // teardown barrier AND the different-key ordinary call waits off the wire,
    // all 4 Ownership reserve slots must be usable concurrently (reaching 16
    // total live without starving any Ownership slot or exceeding 16).
    fixture
        .state
        .hold_ownership_response
        .store(true, Ordering::SeqCst);
    let mut ownership_tasks = tokio::task::JoinSet::new();
    for (index, class) in [
        RuntimeWorkloadClass::Continuity,
        RuntimeWorkloadClass::Control,
        RuntimeWorkloadClass::Continuity,
        RuntimeWorkloadClass::Control,
    ]
    .into_iter()
    .enumerate()
    {
        let ep = fixture
            .transport
            .endpoint(&held_handles[index])
            .await
            .unwrap();
        let transport = fixture.transport.clone();
        ownership_tasks.spawn(async move {
            class
                .scope(
                    transport.native_http_for(
                        &ep,
                        http::Method::POST,
                        ep.control()
                            .unwrap()
                            .join("/runtime/agents/agent-1/manager-ownership/challenge")
                            .unwrap(),
                        serde_json::to_vec(&TestAuthority::new(7).owner()).unwrap(),
                        8192,
                        (Ownership, RuntimeWorkloadClass::Ordinary),
                    ),
                )
                .await
        });
    }
    tokio::time::timeout(Duration::from_secs(3), async {
        while fixture.state.active.load(Ordering::SeqCst) < 16
            || fixture
                .state
                .requests
                .lock()
                .unwrap()
                .iter()
                .filter(|req| req.contains("/manager-ownership/challenge "))
                .count()
                < 4
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("all 4 Ownership slots must reach the wire while 11 ordinary are active + 1 closing");
    assert_eq!(fixture.state.active.load(Ordering::SeqCst), 16);
    assert_eq!(fixture.state.peak_active.load(Ordering::SeqCst), 16);
    assert_eq!(
        fixture.state.opened.load(Ordering::SeqCst),
        opened_before + 4
    );
    assert_eq!(fixture.transport.native_sessions.allocated_count(), 16);
    assert_eq!(fixture.transport.native_sessions.peak_allocated(), 16);
    assert!(!waiting_ordinary.is_finished());
    assert_eq!(
        fixture.transport.native_sessions.closing_pooled_streams(),
        1
    );

    // Complete and recycle all 4 Ownership exchanges while teardown is STILL
    // held; the different-key ordinary call must remain off the wire until the
    // closing K8s task joins.
    fixture
        .state
        .hold_ownership_response
        .store(false, Ordering::SeqCst);
    let mut completed_ownership = 0;
    while let Some(result) =
        tokio::time::timeout(Duration::from_secs(3), ownership_tasks.join_next())
            .await
            .expect("all 4 Ownership calls must complete while 12th ordinary tears down")
    {
        let response = result.unwrap().unwrap();
        assert!(response.status.is_success());
        response.recycle().await.unwrap();
        completed_ownership += 1;
    }
    assert_eq!(completed_ownership, 4);
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert!(!waiting_ordinary.is_finished());
    assert_eq!(
        fixture.state.opened.load(Ordering::SeqCst),
        opened_before + 4
    );
    assert_eq!(
        fixture.transport.native_sessions.closing_pooled_streams(),
        1
    );

    // Release the teardown barrier: the K8s teardown task joins, clears the
    // closing charge, and wakes the waiting different-key ordinary caller so it
    // opens and completes cleanly with peak total <= 16.
    teardown.release.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        while fixture.state.opened.load(Ordering::SeqCst) < opened_before + 5
            || fixture
                .state
                .requests
                .lock()
                .unwrap()
                .iter()
                .filter(|req| req.starts_with("POST /runtime/control "))
                .count()
                < 13
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("waiting different-key ordinary call woke and reached the wire after teardown joined");
    assert_eq!(
        fixture.transport.native_sessions.closing_pooled_streams(),
        0
    );
    assert_eq!(
        fixture.transport.native_sessions.waiting_pooled_exiting(),
        0
    );
    assert_eq!(
        fixture.state.opened.load(Ordering::SeqCst),
        opened_before + 5
    );
    assert!(fixture.state.peak_active.load(Ordering::SeqCst) <= native_pool::MAX_HTTP_SESSIONS);
    assert!(fixture.transport.native_sessions.peak_allocated() <= native_pool::MAX_HTTP_SESSIONS);

    fixture.state.hold_response.store(false, Ordering::SeqCst);
    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(3), waiting_ordinary)
            .await
            .expect("different-key ordinary call completed after teardown joined")
            .unwrap()
            .unwrap(),
        ResponseFrame::Resources(_)
    ));
    while let Some(result) = held_tasks.join_next().await {
        assert!(matches!(
            result.unwrap().unwrap(),
            ResponseFrame::Resources(_)
        ));
    }
    for rt in held_handles {
        fixture.transport.retire(&rt).await.unwrap();
    }
    fixture.transport.retire(&different_key_rt).await.unwrap();
    fixture.drained().await;
    wait_physical_sessions_drained(&fixture).await;
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 32);
}

use super::*;
use crate::auth::RequestAuth;

#[tokio::test(start_paused = true)]
async fn a_hundred_mixed_users_share_one_issuer_across_replicas() {
    use crate::auth::inventory_admission::InventoryAdmission;

    for replicas in 2..=8 {
        let gates: Vec<_> = (0..replicas)
            .map(|_| InventoryAdmission::default())
            .collect();
        let start = tokio::time::Instant::now();
        let arrivals = futures_util::future::join_all((0..100).map(|i| {
            let gate = &gates[i % replicas];
            async move {
                let expedited = tokio::sync::Notify::new();
                let submission = i < 80;
                let control = i >= 95;
                let _permit = if control {
                    None
                } else {
                    Some(gate.admit(&expedited, submission).await.unwrap())
                };
                let at = tokio::time::Instant::now();
                if control {
                    assert_eq!(at, start);
                }
                tokio::time::sleep(Duration::from_millis(55)).await;
                (at, submission)
            }
        }))
        .await;
        for follow_up_ms in [0, 1000, 1700] {
            let mut starts = Vec::new();
            for &(at, submission) in &arrivals {
                starts.push(at);
                if submission {
                    starts.push(at + Duration::from_millis(follow_up_ms));
                }
            }
            starts.sort_unstable();
            assert_eq!(starts.len(), 180);
            assert!(
                starts
                    .windows(51)
                    .all(|b| b[50] - b[0] >= Duration::from_secs(1)),
                "{replicas} replicas, follow-up after {follow_up_ms} ms"
            );
        }
    }
}

#[tokio::test(start_paused = true)]
async fn heavier_follow_up_reads_do_not_inherit_a_small_profile_wave() {
    use crate::auth::inventory_admission::InventoryAdmission;
    use tokio::time::Instant;

    // A replica receives a small share of the initial profiles, then a
    // larger share of ordinary reads while interactive work continues.
    let gate = InventoryAdmission::default();
    let start = Instant::now();
    let reads = futures_util::future::join_all((0..80).map(|i| {
        let gate = &gate;
        async move {
            let profile = i < 8;
            let arrival = match i {
                0..8 => 0,
                8..20 => 1_000 + (i - 8) * 500,
                _ => 7_000 + (i - 20) * 200,
            };
            tokio::time::sleep_until(start + Duration::from_millis(arrival)).await;
            let queued = Instant::now();
            let _permit = gate
                .admit(&tokio::sync::Notify::new(), profile)
                .await
                .unwrap();
            let waited = queued.elapsed();
            tokio::time::sleep(Duration::from_millis(350)).await;
            waited
        }
    }));
    let controls = async {
        for _ in 0..40 {
            gate.observe_interactive();
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    };
    let (_, waits) = tokio::join!(controls, reads);
    let tail = waits[40..].iter().max().unwrap();
    assert!(
        *tail < Duration::from_secs(4),
        "ordinary read queue took {tail:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn follow_up_inventory_leaves_capacity_for_recurring_interactions() {
    use crate::auth::inventory_admission::{InventoryAdmission, MAX_DELAY};
    use tokio::time::Instant;

    for replicas in 1..=8 {
        let gates: Vec<_> = (0..replicas)
            .map(|_| InventoryAdmission::default())
            .collect();
        let start = Instant::now();
        let requests = futures_util::future::join_all((0..100).map(|i| {
            let gate = &gates[i % replicas];
            async move {
                let mut starts = Vec::new();
                if i < 45 {
                    gate.observe_interactive();
                    starts.push(Instant::now());
                    if i < 15 {
                        // Active users continue working while others load their account.
                        for second in 0..8 {
                            let when = start
                                + Duration::from_millis(
                                    1600 + second * 1000 + i as u64 * 1000 / 15,
                                );
                            tokio::time::sleep_until(when).await;
                            gate.observe_interactive();
                            starts.push(Instant::now());
                        }
                        return starts;
                    }
                    tokio::time::sleep(Duration::from_millis(800)).await;
                }
                for profile in [i >= 45, false, false] {
                    let queued = Instant::now();
                    let _permit = gate
                        .admit(&tokio::sync::Notify::new(), profile)
                        .await
                        .unwrap();
                    let admitted = Instant::now();
                    assert!(admitted - queued <= MAX_DELAY + Duration::from_millis(1));
                    starts.extend(std::iter::repeat_n(admitted, 1 + usize::from(profile)));
                    tokio::time::sleep(Duration::from_millis(300)).await;
                }
                starts
            }
        }))
        .await;
        let mut calls: Vec<_> = requests.into_iter().flatten().collect();
        calls.sort_unstable();
        let peak = calls
            .iter()
            .enumerate()
            .map(|(i, &at)| calls.partition_point(|&t| t < at + Duration::from_secs(1)) - i)
            .max()
            .unwrap();
        assert!(
            peak <= 50,
            "{replicas} replicas issued {peak} checks in a second"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn ordinary_reads_share_the_interactive_window_across_replicas() {
    use crate::auth::inventory_admission::InventoryAdmission;
    use tokio::time::Instant;

    let gates = [(); 5].map(|_| InventoryAdmission::default());
    let start = Instant::now();
    let mut checks = futures_util::future::join_all((0..100).map(|i| {
        let gate = &gates[i % gates.len()];
        async move {
            if i < 40 {
                gate.observe_interactive();
                return Instant::now();
            }
            // Each replica sees only four inventory requests at a time.
            let wave = (i - 40) / 20;
            tokio::time::sleep(Duration::from_millis(300 * wave as u64)).await;
            let _permit = gate
                .admit(&tokio::sync::Notify::new(), false)
                .await
                .unwrap();
            let admitted = Instant::now();
            tokio::time::sleep(Duration::from_millis(70)).await;
            admitted
        }
    }))
    .await;
    assert!(checks[..40].iter().all(|time| *time == start));
    checks.sort_unstable();
    assert!(
        checks
            .windows(51)
            .all(|batch| batch[50] - batch[0] >= Duration::from_secs(1)),
        "short ordinary read bursts must not fill the same second as controls"
    );
}

#[tokio::test(start_paused = true)]
async fn staggered_profiles_and_interactions_share_the_issuer_across_replicas() {
    use crate::auth::inventory_admission::InventoryAdmission;
    use tokio::time::Instant;

    for seed in 0..=48_u64 {
        for profile_first in [true, false] {
            let gates = [(); 5].map(|_| InventoryAdmission::default());
            let mut random = seed;
            let started = Instant::now();
            let requests = futures_util::future::join_all((0..100).map(|i| {
                random = random.wrapping_mul(6364136223846793005).wrapping_add(1);
                let replica = if seed == 0 {
                    i
                } else {
                    (random >> 32) as usize
                };
                let gate = &gates[replica % gates.len()];
                async move {
                    if (i >= 55) == profile_first {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                    if i >= 55 {
                        let before = Instant::now();
                        gate.observe_interactive();
                        assert_eq!(before, Instant::now());
                        return vec![before];
                    }
                    let _permit = gate.admit(&tokio::sync::Notify::new(), true).await.unwrap();
                    let admitted = Instant::now();
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    vec![admitted; 2]
                }
            }))
            .await;
            let mut calls: Vec<_> = requests.into_iter().flatten().collect();
            calls.sort_unstable();
            assert_eq!(calls.len(), 155);
            assert!(calls[44] - started < Duration::from_millis(15));
            assert!(
                calls
                    .windows(51)
                    .all(|batch| batch[50] - batch[0] >= Duration::from_secs(1)),
                "seed {seed}, profile first {profile_first}"
            );
        }
    }
}

#[tokio::test(start_paused = true)]
async fn interactive_wave_leaves_room_for_authorized_inventory() {
    use crate::auth::inventory_admission::{InventoryAdmission, MAX_DELAY};
    use tokio::time::Instant;

    // Independent subjects. A single profile request does both userinfo and
    // introspection, then the client reads quota and its inventory in order.
    for replicas in 1..=8 {
        for actions in [1, 10, 20, 30, 40] {
            let gates = (0..replicas)
                .map(|_| InventoryAdmission::default())
                .collect::<Vec<_>>();
            let start = Instant::now();
            let requests = futures_util::future::join_all((0..100).map(|i| {
                let gate = &gates[i % gates.len()];
                async move {
                    let expedited = tokio::sync::Notify::new();
                    if i < actions {
                        gate.observe_interactive();
                        assert_eq!(Instant::now(), start);
                        return vec![start];
                    }
                    let mut starts = Vec::new();
                    for profile in [true, false, false] {
                        let queued = Instant::now();
                        let permit = gate.admit(&expedited, profile).await.unwrap();
                        let admitted = Instant::now();
                        assert!(admitted - queued <= MAX_DELAY + Duration::from_millis(1));
                        starts.extend(std::iter::repeat_n(admitted, 1 + usize::from(profile)));
                        tokio::time::sleep(Duration::from_millis(250)).await;
                        drop(permit);
                    }
                    starts
                }
            }))
            .await;
            let mut checks = requests.into_iter().flatten().collect::<Vec<_>>();
            assert_eq!(checks.len(), 400 - 3 * actions);
            checks.sort_unstable();
            let peak = checks
                .iter()
                .map(|&t| {
                    checks.partition_point(|&u| u < t + Duration::from_secs(1))
                        - checks.partition_point(|&u| u < t)
                })
                .max()
                .unwrap();
            assert!(peak <= 50, "{replicas} replicas with {actions} immediate checks issued {peak} verifications in a second");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn small_profile_waves_leave_time_for_follow_up_inventory() {
    use crate::auth::inventory_admission::InventoryAdmission;
    use tokio::time::Instant;

    for replicas in 1..=8 {
        let gates: Vec<_> = (0..replicas)
            .map(|_| InventoryAdmission::default())
            .collect();
        for lag in [20, 55, 125] {
            let requests =
                futures_util::future::join_all(gates.iter().cycle().take(8 * replicas).map(
                    |gate| async move {
                        let expedited = tokio::sync::Notify::new();
                        let mut starts = Vec::new();
                        for profile in [true, false] {
                            let queued = Instant::now();
                            let permit = gate.admit(&expedited, profile).await.unwrap();
                            let started = Instant::now();
                            assert!(
                                started - queued < Duration::from_millis(3800),
                                "unnecessary wait on {replicas} replicas: {:?}",
                                started - queued
                            );
                            starts.extend(std::iter::repeat_n(started, 1 + usize::from(profile)));
                            tokio::time::sleep(Duration::from_millis(lag)).await;
                            drop(permit);
                            tokio::time::sleep(Duration::from_millis(50)).await;
                        }
                        starts
                    },
                ))
                .await;
            let mut starts: Vec<_> = requests.into_iter().flatten().collect();
            starts.sort_unstable();
            assert!(
                starts
                    .windows(51)
                    .all(|s| s[50] - s[0] >= Duration::from_secs(1)),
                "{replicas} replicas, {lag} ms"
            );
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_hundred_profile_reads_can_continue_to_quota_and_inventory() {
    use crate::auth::inventory_admission::InventoryAdmission;

    for replicas in 1..=8 {
        let gates: Vec<_> = (0..replicas)
            .map(|_| InventoryAdmission::default())
            .collect();
        let requests = futures_util::future::join_all((0..100).map(|i| {
            let gate = &gates[i % replicas];
            async move {
                let expedited = tokio::sync::Notify::new();
                let mut starts = Vec::new();
                for step in 0..4 {
                    let profile = step == 0;
                    {
                        let _permit = gate.admit(&expedited, profile).await.unwrap();
                        let start = tokio::time::Instant::now();
                        starts.push(start);
                        if profile {
                            starts.push(start);
                        }
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                starts
            }
        }))
        .await;
        let mut starts: Vec<_> = requests.into_iter().flatten().collect();
        starts.sort_unstable();
        let peak = starts
            .iter()
            .map(|&at| {
                starts.partition_point(|&t| t < at + Duration::from_secs(1))
                    - starts.partition_point(|&t| t < at)
            })
            .max()
            .unwrap();
        assert!(
            peak <= 50,
            "{replicas} replicas issued {peak} checks in a second"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn mixed_read_bursts_do_not_inherit_earlier_replicas_timing() {
    use crate::auth::inventory_admission::InventoryAdmission;

    let gates = [(); 8].map(|_| InventoryAdmission::default());
    for round in 0..12 {
        let reads = futures_util::future::join_all((0..100).map(|i| {
            let replica = if (6..10).contains(&round) {
                [19, 35, 49, 62, 74, 84, 93].partition_point(|&n| n <= i)
            } else {
                i % gates.len()
            };
            let gate = &gates[replica];
            let control = i >= 90;
            let profile = !control
                && match round {
                    0..=6 => (i / gates.len()) % 2 == 0,
                    7 => (i / gates.len()) % 2 == 1,
                    8 | 10 => i < 45,
                    _ => i >= 45,
                };
            async move {
                let expedited = tokio::sync::Notify::new();
                let _permit = if control || matches!(i, 60 | 61) {
                    None
                } else {
                    Some(gate.admit(&expedited, profile).await.unwrap())
                };
                let start = tokio::time::Instant::now();
                tokio::time::sleep(Duration::from_millis(369)).await;
                (start, profile)
            }
        }))
        .await;
        let mut starts: Vec<_> = reads
            .into_iter()
            .flat_map(|(start, profile)| std::iter::repeat_n(start, if profile { 2 } else { 1 }))
            .collect();
        starts.sort_unstable();
        assert!(
            starts
                .windows(51)
                .all(|b| b[50] - b[0] >= Duration::from_secs(1)),
            "mixed wave {round}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn early_completion_only_releases_a_small_batch_of_live_checks() {
    use crate::auth::inventory_admission::InventoryAdmission;

    for (profiles, released) in [(4, true), (5, false)] {
        let gate = InventoryAdmission::default();
        let expedited = tokio::sync::Notify::new();
        let mut starts = futures_util::future::join_all((0..=profiles).map(|_| async {
            let _permit = gate.admit(&expedited, true).await.unwrap();
            let start = tokio::time::Instant::now();
            tokio::time::sleep(Duration::from_millis(55)).await;
            start
        }))
        .await;
        starts.sort_unstable();
        assert_eq!(starts[1] - starts[0] < Duration::from_millis(100), released);
    }
}

#[tokio::test(start_paused = true)]
async fn replica_local_batches_do_not_flush_a_shared_issuer_on_the_first_release() {
    use crate::auth::inventory_admission::InventoryAdmission;

    for replicas in [1, 2, 4, 8] {
        let gates: Vec<_> = (0..replicas)
            .map(|_| InventoryAdmission::default())
            .collect();
        let expedited = tokio::sync::Notify::new();
        let mut starts = futures_util::future::join_all((0..100).map(|i| {
            let gate = &gates[i % replicas];
            let expedited = &expedited;
            async move {
                let _permit = gate.admit(expedited, false).await.unwrap();
                let start = tokio::time::Instant::now();
                tokio::time::sleep(Duration::from_millis(55)).await;
                start
            }
        }))
        .await;
        starts.sort_unstable();
        assert!(
            starts
                .windows(51)
                .all(|b| b[50] - b[0] >= Duration::from_secs(1)),
            "{replicas} replicas"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn profile_bursts_budget_both_live_checks_even_when_mixed_with_normal_reads() {
    use crate::auth::inventory_admission::InventoryAdmission;

    for (replicas, mixed) in [(2, false), (4, false), (2, true), (4, true)] {
        let gates: Vec<_> = (0..replicas)
            .map(|_| InventoryAdmission::default())
            .collect();
        let expedited = tokio::sync::Notify::new();
        let reads = futures_util::future::join_all((0..100).map(|i| {
            let gate = &gates[i % replicas];
            let expedited = &expedited;
            let profile = !mixed || i / replicas % 2 == 0;
            async move {
                let _permit = gate.admit(expedited, profile).await.unwrap();
                let start = tokio::time::Instant::now();
                tokio::time::sleep(Duration::from_millis(55)).await;
                (start, profile)
            }
        }))
        .await;
        let mut checks = Vec::new();
        for (start, profile) in reads {
            checks.push(start);
            if profile {
                checks.push(start);
            }
        }
        checks.sort_unstable();
        assert!(
            checks
                .windows(51)
                .all(|b| b[50] - b[0] >= Duration::from_secs(1)),
            "{replicas} replicas, mixed={mixed}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_hundred_reads_do_not_recreate_the_burst_after_the_initial_batch() {
    use crate::auth::inventory_admission::InventoryAdmission;

    let gate = InventoryAdmission::default();
    let expedited = tokio::sync::Notify::new();
    let mut starts = futures_util::future::join_all((0..100).map(|_| async {
        let _permit = gate.admit(&expedited, false).await.unwrap();
        let start = tokio::time::Instant::now();
        tokio::time::sleep(Duration::from_millis(10)).await;
        start
    }))
    .await;
    starts.sort_unstable();
    assert!(
        starts[99] - starts[0] < Duration::from_secs(3),
        "ordinary reads without controls must retain their shorter burst window"
    );
    assert!(
        starts
            .windows(51)
            .all(|batch| batch[50] - batch[0] >= Duration::from_secs(1)),
        "a rolling second must not contain more than half the burst"
    );
}

#[tokio::test]
async fn control_never_waits_for_a_profile_on_the_same_bearer() {
    let f = Fixture::new().await;
    let gate = f.block().await;
    let token = "fixture-one-owner";
    let profile = verify_optional_metadata(
        &f.auth,
        Some(&f.metadata),
        token,
        Duration::from_secs(2),
        BearerUse::Profile,
    );
    tokio::pin!(profile);
    assert!(futures_util::poll!(&mut profile).is_pending());
    let control = request(&f, token, false);
    f.arrived(1).await;
    gate.release.add_permits(1);
    assert!(control.await.unwrap().unwrap().is_some());
    assert_eq!(f.control.userinfo_calls.load(Ordering::SeqCst), 0);
    gate.release.add_permits(1);
    profile.await.unwrap();
    assert_eq!(f.control.introspection_calls.load(Ordering::SeqCst), 2);
    assert_eq!(f.control.userinfo_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn browser_reads_join_one_paced_batch_while_control_expedites_its_bearer() {
    use axum::{body::Body, http::Request, middleware::from_fn_with_state};
    use tower::ServiceExt;

    let f = Fixture::new().await;
    let gate = f.block().await;
    let app = Router::new()
        .fallback(|| async { StatusCode::OK })
        .layer(from_fn_with_state(
            f.auth.clone(),
            crate::auth::middleware::attach_subject,
        ));
    let send = |method: &str, path: &str, index: usize| {
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header("authorization", format!("Bearer paced-{index}"))
            .body(Body::empty())
            .unwrap();
        tokio::spawn(app.clone().oneshot(req))
    };
    let mut requests: Vec<_> = (0..8).map(|i| send("GET", "/api/v1/agents", i)).collect();
    f.arrived(8).await;
    for (method, path) in [
        ("GET", "/api/v1/account/quota"),
        ("HEAD", "/api/v1/account/quota"),
        ("GET", "/api/v1/usage"),
        ("GET", "/api/v2/ui/transport"),
        ("GET", "/api/v2/ui/task-experience"),
        ("GET", "/api/v1/defaults"),
        ("GET", "/api/v1/agents/provenance"),
        ("GET", "/auth/session"),
    ] {
        requests.push(send(method, path, requests.len()));
    }
    let arrivals = &f.control.arrivals;
    assert!(
        tokio::time::timeout(Duration::from_millis(50), arrivals.acquire())
            .await
            .is_err(),
        "ordinary reads must not bypass the initial batch"
    );
    requests.push(send("POST", "/api/v1/agents/agent/stop", 8));
    tokio::time::timeout(Duration::from_millis(200), arrivals.acquire())
        .await
        .expect("stop must expedite a queued read")
        .unwrap()
        .forget();
    gate.release.add_permits(requests.len());
    for request in requests {
        assert_eq!(request.await.unwrap().unwrap().status(), StatusCode::OK);
    }
    assert_eq!(f.control.introspection_calls.load(Ordering::SeqCst), 16);
    assert_eq!(f.control.userinfo_calls.load(Ordering::SeqCst), 1);
}

fn request(
    f: &Fixture,
    token: &str,
    inventory: bool,
) -> tokio::task::JoinHandle<Result<Option<RequestAuth>, layer2_core::StoreError>> {
    let auth = f.auth.clone();
    let mut headers = HeaderMap::new();
    headers.insert("authorization", format!("Bearer {token}").parse().unwrap());
    tokio::spawn(async move {
        let usage = if inventory {
            BearerUse::Read
        } else {
            BearerUse::Request
        };
        auth.resolve_request_with_proxy_inventory(
            &headers, inventory, None, None, false, false, usage, None,
        )
        .await
    })
}

#[tokio::test]
async fn inventory_burst_shares_queued_verification_with_priority_control() {
    let f = Fixture::new().await;
    let gate = f.block().await;
    let mut requests: Vec<_> = (0..8)
        .map(|i| request(&f, &format!("fixture-immediate-{i}"), true))
        .collect();
    f.arrived(8).await;
    let queued = "fixture-queued";
    requests.push(request(&f, queued, true));
    f.callers(queued, 1).await;
    let arrivals = &f.control.arrivals;
    assert!(
        tokio::time::timeout(Duration::from_millis(50), arrivals.acquire())
            .await
            .is_err(),
        "additional inventory leaders must wait before their first live check"
    );
    requests.push(request(&f, queued, false));
    tokio::time::timeout(Duration::from_millis(200), arrivals.acquire())
        .await
        .expect("the control must expedite the shared verification")
        .unwrap()
        .forget();
    gate.release.add_permits(9);
    for req in requests {
        assert!(req.await.unwrap().unwrap().is_some());
    }
    assert_eq!(f.control.introspection_calls.load(Ordering::SeqCst), 9);
}

#[tokio::test]
async fn one_hundred_distinct_inventory_subjects_get_one_check_each() {
    let f = Fixture::new().await;
    f.control.token_subjects.store(true, Ordering::SeqCst);
    let requests: Vec<_> = (0..100)
        .map(|i| request(&f, &format!("fixture-list-{i}"), true))
        .collect();
    for (i, req) in requests.into_iter().enumerate() {
        let owner = req.await.unwrap().unwrap().unwrap();
        assert_eq!(
            owner.subject.as_str(),
            format!("fixture-subject-fixture-list-{i}")
        );
    }
    assert_eq!(f.control.introspection_calls.load(Ordering::SeqCst), 100);
}

#[tokio::test]
async fn cancelling_inventory_waiters_releases_admission_for_fresh_checks() {
    let f = Fixture::new().await;
    let gate = f.block().await;
    let mut requests = Vec::new();
    for i in 0..crate::auth::inventory_admission::MAX_INVENTORY {
        let token = format!("fixture-list-{i}");
        requests.push(request(&f, &token, true));
        f.callers(&token, 1).await;
    }
    f.arrived(8).await;
    let overflow = request(&f, "fixture-overflow", true).await.unwrap();
    assert!(matches!(
        overflow,
        Err(layer2_core::StoreError::Unavailable(_))
    ));
    for req in &requests {
        req.abort();
    }
    for req in requests {
        assert!(matches!(req.await, Err(error) if error.is_cancelled()));
    }
    let before = f.control.introspection_calls.load(Ordering::SeqCst);
    assert_eq!(
        before, 8,
        "cancelled waiters must not dispatch an introspection"
    );
    gate.release.add_permits(65);
    assert!(request(&f, "fixture-overflow", true)
        .await
        .unwrap()
        .unwrap()
        .is_some());
    assert_eq!(
        f.control.introspection_calls.load(Ordering::SeqCst),
        before + 1
    );
}

#[tokio::test]
async fn inventory_admission_leaves_the_live_verification_budget_intact() {
    let f = Fixture::new().await;
    let gate = f.block().await;
    let active: Vec<_> = (0..8)
        .map(|i| request(&f, &format!("fixture-active-{i}"), true))
        .collect();
    f.arrived(8).await;
    let auth = f.auth.clone();
    let token = "fixture-late-check";
    let queued = tokio::spawn(async move {
        verify_optional_metadata(
            &auth,
            None,
            token,
            Duration::from_millis(300),
            BearerUse::Read,
        )
        .await
    });
    f.callers(token, 1).await;
    *f.control.gate.write().await = None;
    gate.release.add_permits(8);
    for req in active {
        assert!(req.await.unwrap().unwrap().is_some());
    }
    assert!(
        queued.await.unwrap().is_ok(),
        "admission time must not consume the live check budget"
    );
    assert_eq!(f.control.introspection_calls.load(Ordering::SeqCst), 9);
}

#[tokio::test]
async fn inventory_waiter_verifies_on_the_first_returned_slot() {
    let f = Fixture::new().await;
    let gate = f.block().await;
    let mut requests = (0..8)
        .map(|i| request(&f, &format!("active-{i}"), true))
        .collect::<Vec<_>>();
    f.arrived(8).await;
    requests.push(request(&f, "waiting-list", true));
    f.callers("waiting-list", 1).await;
    assert!(
        tokio::time::timeout(Duration::from_millis(40), f.control.arrivals.acquire())
            .await
            .is_err()
    );
    gate.release.add_permits(1);
    tokio::time::timeout(Duration::from_millis(400), f.control.arrivals.acquire())
        .await
        .expect("a returned capacity slot wakes a list verification")
        .unwrap()
        .forget();
    gate.release.add_permits(8);
    for task in requests {
        assert!(task.await.unwrap().unwrap().is_some());
    }
    assert_eq!(f.control.introspection_calls.load(Ordering::SeqCst), 9);
}

#[tokio::test]
async fn long_provider_throttle_on_one_hundred_lists_never_retries_upstream() {
    let f = Fixture::new().await;
    f.control.status.store(429, Ordering::SeqCst);
    let requests: Vec<_> = (0..100)
        .map(|i| request(&f, &format!("throttled-list-{i}"), true))
        .collect();
    for req in requests {
        assert!(matches!(
            req.await.unwrap(),
            Err(layer2_core::StoreError::Unavailable(_))
        ));
    }
    assert_eq!(f.control.introspection_calls.load(Ordering::SeqCst), 100);
    assert_eq!(f.control.userinfo_calls.load(Ordering::SeqCst), 0);

    f.control.status.store(200, Ordering::SeqCst);
    assert!(request(&f, "throttled-list-0", true)
        .await
        .unwrap()
        .is_err());
    assert!(request(&f, "independent-control", false)
        .await
        .unwrap()
        .unwrap()
        .is_some());
    assert_eq!(f.control.introspection_calls.load(Ordering::SeqCst), 101);
}

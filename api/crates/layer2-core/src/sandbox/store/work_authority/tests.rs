use super::*;
use crate::profiles::{WorkspaceLocation, WorkspaceProfileContent, WorkspaceProfileSnapshot};
use crate::sandbox::{WorkspaceOrigin, WorkspaceSource, WorkspaceStatus, WorkspaceWorkState};
use std::sync::atomic::AtomicUsize;

fn authority() -> WorkAuthority {
    let now = "2026-11-14T00:00:00Z";
    let mut work = WorkspaceWorkState::new(now.into());
    work.claim("original".into(), now, "2026-11-14T00:00:15Z".into())
        .unwrap();
    WorkAuthority::new(
        ClaimedWork::Workspace(Box::new(Workspace {
            id: crate::WorkspaceId("wks_renewal".into()),
            sandbox_id: crate::SandboxId("sbx_renewal".into()),
            owner: crate::SubjectId("owner".into()),
            origin: WorkspaceOrigin::Manual,
            profile: WorkspaceProfileSnapshot {
                id: crate::WorkspaceProfileId("wkp_renewal".into()),
                revision: 1,
                digest: "a".repeat(64),
                content: WorkspaceProfileContent {
                    location: WorkspaceLocation::Directory {
                        name: "project".into(),
                    },
                    name: "project".into(),
                    setup_commands: vec![],
                    agent_profiles: vec![],
                },
            },
            name: "project".into(),
            path: "/home/cma/project".into(),
            source: WorkspaceSource::Empty,
            resolved_commit: None,
            status: WorkspaceStatus::Preparing,
            work,
            next_worktree_number: 1,
            created_at: now.into(),
            ready_at: None,
            failed: None,
            removed_at: None,
            revision: 2,
        })),
        Instant::now(),
    )
}

fn grant() -> Result<Option<WorkLeaseGrant>, SandboxStoreError> {
    WorkLeaseGrant::new("2026-11-14T00:00:15Z".into(), 15_000).map(Some)
}

#[tokio::test(start_paused = true)]
async fn long_effect_is_renewed_every_three_seconds_and_scope_closes() {
    let authority = authority();
    let starts = Mutex::new(Vec::new());
    let start = Instant::now();
    let result = authority
        .run(
            async {
                assert_eq!(WorkAuthority::current()?.len(), 1);
                tokio::time::sleep(Duration::from_secs(32)).await;
                Ok(42)
            },
            || async {
                starts.lock().unwrap().push(Instant::now() - start);
                grant()
            },
        )
        .await;
    assert_eq!(result, Ok(42));
    assert_eq!(
        *starts.lock().unwrap(),
        (0..=10)
            .map(|tick| Duration::from_secs(tick * 3))
            .collect::<Vec<_>>()
    );
    assert!(authority.deadline().is_err());
    assert!(!WorkAuthority::active());
}

#[tokio::test(start_paused = true)]
async fn refused_initial_renewal_never_polls_effect() {
    let polls = AtomicUsize::new(0);
    let result = authority()
        .run(
            async {
                polls.fetch_add(1, Ordering::SeqCst);
                Ok(())
            },
            || async { Ok(None) },
        )
        .await;
    assert_eq!(result, Err(SandboxStoreError::Conflict));
    assert_eq!(polls.load(Ordering::SeqCst), 0);
}

#[tokio::test(start_paused = true)]
async fn late_reply_cannot_revive_original_deadline_or_poll_effect() {
    let authority = authority();
    tokio::time::advance(Duration::from_secs(14)).await;
    let polls = AtomicUsize::new(0);
    let result = authority
        .run(
            async {
                polls.fetch_add(1, Ordering::SeqCst);
                Ok(())
            },
            || async {
                tokio::time::sleep(Duration::from_secs(2)).await;
                grant()
            },
        )
        .await;
    assert_eq!(result, Err(SandboxStoreError::Conflict));
    assert_eq!(polls.load(Ordering::SeqCst), 0);
    assert!(authority.deadline().is_err());
}

#[tokio::test(start_paused = true)]
async fn renewal_uncertainty_drops_pending_work_within_bounded_call() {
    struct Dropped(Arc<AtomicBool>);
    impl Drop for Dropped {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    let dropped = Arc::new(AtomicBool::new(false));
    let work_guard = Dropped(dropped.clone());
    let calls = AtomicUsize::new(0);
    let start = Instant::now();
    let result = authority()
        .run(
            async {
                let _guard = work_guard;
                std::future::pending::<Result<(), SandboxStoreError>>().await
            },
            || async {
                if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                    grant()
                } else {
                    std::future::pending().await
                }
            },
        )
        .await;
    assert_eq!(result, Err(SandboxStoreError::Conflict));
    assert_eq!(start.elapsed(), Duration::from_secs(6));
    assert!(dropped.load(Ordering::SeqCst));
}

#[tokio::test(start_paused = true)]
async fn renewal_can_wait_for_a_lock_held_by_the_work() {
    let row = tokio::sync::Mutex::new(());
    let calls = AtomicUsize::new(0);
    let start = Instant::now();
    let result = authority()
        .run(
            async {
                let _locked = row.lock().await;
                tokio::time::sleep(Duration::from_secs(4)).await;
                Ok(42)
            },
            || async {
                if calls.fetch_add(1, Ordering::SeqCst) != 0 {
                    let _locked = row.lock().await;
                }
                grant()
            },
        )
        .await;
    assert_eq!(result, Ok(42));
    assert_eq!(start.elapsed(), Duration::from_secs(4));
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[tokio::test(start_paused = true)]
async fn request_start_bounds_even_a_successful_delayed_receipt() {
    let authority = authority();
    let start = Instant::now();
    tokio::time::advance(Duration::from_secs(2)).await;
    authority.accept(start, grant().unwrap().unwrap()).unwrap();
    assert_eq!(
        authority.deadline().unwrap(),
        start + Duration::from_secs(15)
    );
    tokio::time::advance(Duration::from_secs(13)).await;
    assert!(authority
        .accept(Instant::now(), grant().unwrap().unwrap())
        .is_err());
}

#[tokio::test(start_paused = true)]
async fn renewed_work_bias_prefers_expiry_then_renewal_then_work() {
    for (grant_millis, work_ready_at, renewals, hold_second_renewal) in [
        (3000, 3, 1, false),
        (4000, 4, 2, true),
        (15000, 3, 2, false),
    ] {
        let authority = authority();
        let calls = AtomicUsize::new(0);
        let finishes = AtomicUsize::new(0);
        let start = Instant::now();
        let result = authority
            .run_observed(
                async {
                    tokio::time::sleep_until(start + Duration::from_secs(work_ready_at)).await;
                    finishes.fetch_add(1, Ordering::SeqCst);
                    Ok(42)
                },
                || async {
                    let call = calls.fetch_add(1, Ordering::SeqCst);
                    if hold_second_renewal && call == 1 {
                        return std::future::pending().await;
                    }
                    WorkLeaseGrant::new("2026-11-14T00:00:15Z".into(), grant_millis).map(Some)
                },
            )
            .await;

        assert_eq!(start.elapsed(), Duration::from_secs(work_ready_at));
        assert_eq!(calls.load(Ordering::SeqCst), renewals);
        if grant_millis < 15000 {
            assert!(matches!(
                result,
                Err(WorkAuthorityFailure::Authority(SandboxStoreError::Conflict))
            ));
            assert_eq!(finishes.load(Ordering::SeqCst), 0);
        } else {
            assert!(matches!(result, Ok(42)));
            assert_eq!(finishes.load(Ordering::SeqCst), 1);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn initial_renewal_preserves_timeout_refusal_error_and_invalid_grant() {
    for mode in 0..4 {
        let authority = authority();
        let polls = AtomicUsize::new(0);
        let result = authority
            .run_observed(
                async {
                    polls.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                },
                || async {
                    match mode {
                        0 => std::future::pending().await,
                        1 => Ok(None),
                        2 => Err(SandboxStoreError::Unavailable("renewal error".into())),
                        _ => {
                            tokio::time::sleep(Duration::from_secs(1)).await;
                            WorkLeaseGrant::new("2026-11-14T00:00:15Z".into(), 1000).map(Some)
                        }
                    }
                },
            )
            .await;

        match (mode, result) {
            (0, Err(WorkAuthorityFailure::RenewalTimeout))
            | (1, Err(WorkAuthorityFailure::RenewalRefused))
            | (3, Err(WorkAuthorityFailure::InvalidGrant(SandboxStoreError::Conflict))) => {}
            (2, Err(WorkAuthorityFailure::Renewal(SandboxStoreError::Unavailable(detail)))) => {
                assert_eq!(detail, "renewal error");
            }
            (mode, other) => panic!("unexpected initial renewal result for {mode}: {other:?}"),
        }
        assert_eq!(polls.load(Ordering::SeqCst), 0);
        assert!(authority.deadline().is_err());
    }
}

#[tokio::test(start_paused = true)]
async fn work_authority_binds_only_the_exact_workspace_parent() {
    let claimed = authority();
    let ClaimedWork::Workspace(workspace) = claimed.claimed() else {
        panic!("expected claimed workspace");
    };
    let mut parent = crate::sandbox::tests::sandbox();
    parent.id = workspace.sandbox_id.clone();
    parent.owner = workspace.owner.clone();

    let mut foreign_id = parent.clone();
    foreign_id.id = crate::SandboxId("sbx_other".into());
    let mut foreign_owner = parent.clone();
    foreign_owner.owner = crate::SubjectId("other".into());
    assert!(matches!(
        claimed.clone().with_parent(foreign_id),
        Err(SandboxStoreError::Conflict)
    ));
    assert!(matches!(
        claimed.clone().with_parent(foreign_owner),
        Err(SandboxStoreError::Conflict)
    ));

    let sandbox_authority = WorkAuthority::new(
        ClaimedWork::Sandbox(Box::new(parent.clone())),
        Instant::now(),
    );
    assert!(matches!(
        sandbox_authority.with_parent(parent.clone()),
        Err(SandboxStoreError::Conflict)
    ));

    let bound = claimed.with_parent(parent.clone()).unwrap();
    assert_eq!(bound.parent(), Some(&parent));
}

#[tokio::test(start_paused = true)]
async fn current_work_chain_refuses_an_expired_ancestor_with_a_live_child() {
    let ancestor = authority();
    tokio::time::advance(Duration::from_secs(WORK_LEASE_SECONDS)).await;
    let child = authority();
    assert!(child.deadline().is_ok());

    CURRENT
        .scope(vec![ancestor, child], async {
            assert!(matches!(
                WorkAuthority::current(),
                Err(SandboxStoreError::Conflict)
            ));
        })
        .await;
    assert!(WorkAuthority::current().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn deadline_refuses_closed_live_scope_and_a_poisoned_lock() {
    let closed = authority();
    let stored = *closed.validity.until.lock().unwrap();
    assert!(stored > Instant::now());
    closed.validity.closed.store(true, Ordering::Release);
    assert_eq!(closed.deadline(), Err(SandboxStoreError::Conflict));
    assert_eq!(*closed.validity.until.lock().unwrap(), stored);

    let poisoned = authority();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _held = poisoned.validity.until.lock().unwrap();
        panic!("poison the authority deadline lock");
    }));
    assert!(result.is_err());
    assert_eq!(poisoned.deadline(), Err(SandboxStoreError::Conflict));
    assert_eq!(
        poisoned.accept(Instant::now(), grant().unwrap().unwrap()),
        Err(SandboxStoreError::Conflict),
    );
}

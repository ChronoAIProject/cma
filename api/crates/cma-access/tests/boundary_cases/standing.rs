use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex, OnceLock,
};

use cma_access::{
    account_standing::{AccountDeletionError, AccountStanding, OpeningAccountStanding},
    deferred_standing::{
        peek_deferred_opening_standing, require_deferred_opening_standing,
        scope_deferred_opening_standing, DeferredStandingRefusal,
    },
};
use cma_types::SubjectId;

struct Standing {
    calls: AtomicUsize,
    erasing: Result<bool, AccountDeletionError>,
}

#[async_trait::async_trait]
impl AccountStanding for Standing {
    async fn erasing(&self, _: &SubjectId) -> Result<bool, AccountDeletionError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.erasing.clone()
    }
}

#[tokio::test]
async fn authoritative_default_forwards_the_subject_and_result() {
    struct BySubject;

    #[async_trait::async_trait]
    impl AccountStanding for BySubject {
        async fn erasing(&self, subject: &SubjectId) -> Result<bool, AccountDeletionError> {
            match subject.as_str() {
                "available" => Ok(false),
                "erasing" => Ok(true),
                "conflict" => Err(AccountDeletionError::Conflict),
                _ => panic!("unexpected subject"),
            }
        }
    }

    let source: Arc<dyn AccountStanding> = Arc::new(BySubject);
    for (subject, expected) in [
        ("available", Ok(false)),
        ("erasing", Ok(true)),
        ("conflict", Err(AccountDeletionError::Conflict)),
    ] {
        assert_eq!(
            source.authoritative(&SubjectId::new(subject)).await,
            expected
        );
    }
}

#[tokio::test]
async fn opening_reuses_only_the_same_source_and_subject() {
    let backing = Arc::new(Standing {
        calls: AtomicUsize::new(0),
        erasing: Ok(false),
    });
    let source: Arc<dyn AccountStanding> = backing.clone();
    let other: Arc<dyn AccountStanding> = Arc::new(Standing {
        calls: AtomicUsize::new(0),
        erasing: Ok(false),
    });
    let amy = SubjectId::new("amy");
    let ben = SubjectId::new("ben");
    let opening = OpeningAccountStanding::check(&source, &amy)
        .await
        .unwrap()
        .unwrap();
    assert!(opening.covers(&source.clone(), &amy));
    assert!(!opening.covers(&source, &ben));
    assert!(!opening.covers(&other, &amy));
    assert_eq!(backing.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn deferred_scope_preserves_denial_order_and_does_not_publish_it() {
    for (erasing, expected) in [
        (Ok(true), Err(DeferredStandingRefusal::Erasing)),
        (
            Err(AccountDeletionError::Conflict),
            Err(DeferredStandingRefusal::Unavailable),
        ),
        (Ok(false), Ok(())),
    ] {
        let backing = Arc::new(Standing {
            calls: AtomicUsize::new(0),
            erasing: erasing.clone(),
        });
        let source: Arc<dyn AccountStanding> = backing.clone();
        let subject = SubjectId::new("amy");
        let published = Arc::new(OnceLock::new());
        let (answer, standing) = scope_deferred_opening_standing(
            source.clone(),
            subject.clone(),
            published.clone(),
            None,
            async {
                assert!(peek_deferred_opening_standing(&source, &SubjectId::new("ben")).is_none());
                assert_eq!(
                    require_deferred_opening_standing(&SubjectId::new("ben")).await,
                    Ok(())
                );
                assert_eq!(backing.calls.load(Ordering::SeqCst), 0);
                let peek = peek_deferred_opening_standing(&source, &subject).unwrap();
                assert_eq!(peek.await, expected);
                assert_eq!(require_deferred_opening_standing(&subject).await, expected);
                assert_eq!(require_deferred_opening_standing(&subject).await, Ok(()));
                17
            },
        )
        .await;
        assert_eq!(answer, 17);
        assert_eq!(backing.calls.load(Ordering::SeqCst), 1);
        match erasing {
            Ok(false) => {
                assert!(standing.unwrap().unwrap().covers(&source, &subject));
                assert!(published.get().unwrap().covers(&source, &subject));
            }
            Ok(true) => {
                assert!(matches!(standing, Ok(None)));
                assert!(published.get().is_none());
            }
            Err(error) => {
                assert!(matches!(standing, Err(actual) if actual == error));
                assert!(published.get().is_none());
            }
        }
    }
}

#[tokio::test]
async fn deferred_scope_keeps_joined_refusals_and_maps_cancelled_tasks() {
    let backing = Arc::new(Standing {
        calls: AtomicUsize::new(0),
        erasing: Ok(false),
    });
    let source: Arc<dyn AccountStanding> = backing.clone();
    for (cancelled, expected) in [
        (false, AccountDeletionError::Conflict),
        (true, AccountDeletionError::Unavailable),
    ] {
        let task = if cancelled {
            let task = tokio::spawn(std::future::pending());
            task.abort();
            task
        } else {
            tokio::spawn(async { Err(AccountDeletionError::Conflict) })
        };
        let published = Arc::new(OnceLock::new());
        let (answer, standing) = scope_deferred_opening_standing(
            source.clone(),
            SubjectId::new("amy"),
            published.clone(),
            Some(task),
            async { 19 },
        )
        .await;
        assert_eq!(answer, 19);
        assert_eq!(standing.err(), Some(expected));
        assert!(published.get().is_none());
    }
    assert_eq!(backing.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test(start_paused = true)]
async fn dropping_the_deferred_scope_aborts_its_unclaimed_task() {
    use std::{future::pending, time::Duration};
    use tokio::sync::oneshot;

    let backing = Arc::new(Standing {
        calls: AtomicUsize::new(0),
        erasing: Ok(false),
    });
    let published = Arc::new(OnceLock::new());
    let (task_lifetime, task_dropped) = oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        let _task_lifetime = task_lifetime;
        pending().await
    });
    let (scope_entered, entered) = oneshot::channel();
    let scope = tokio::spawn(scope_deferred_opening_standing(
        backing.clone(),
        SubjectId::new("amy"),
        published.clone(),
        Some(task),
        async move {
            scope_entered.send(()).unwrap();
            pending::<()>().await;
        },
    ));
    entered.await.unwrap();
    scope.abort();
    assert!(scope.await.err().unwrap().is_cancelled());
    assert!(tokio::time::timeout(Duration::from_secs(1), task_dropped)
        .await
        .unwrap()
        .is_err());
    assert!(published.get().is_none());
    assert_eq!(backing.calls.load(Ordering::SeqCst), 0);
}

use cma_access::{
    deferred_standing::{
        authorize_after_deferred_standing, claim_deferred_standing, DeferredAuthorization,
    },
    CallerContext,
};
use cma_types::{
    resource_access::{
        AccessPurpose, CredentialContext, CredentialSource, ResourceActor, ResourceCapability,
        ResourceTarget,
    },
    AgentId, Authorization, Caller,
};

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum OpeningError {
    Deferred(DeferredStandingRefusal),
    Local,
    Snapshot,
    Binding,
    Execution,
}

impl From<DeferredStandingRefusal> for OpeningError {
    fn from(value: DeferredStandingRefusal) -> Self {
        Self::Deferred(value)
    }
}

struct Access {
    source: Arc<dyn AccountStanding>,
    refuse_local: bool,
    refuse_execution: bool,
    refuse_snapshot: bool,
    effects: Mutex<Vec<&'static str>>,
    local_checks: AtomicUsize,
    snapshots: AtomicUsize,
    bindings: AtomicUsize,
}

#[async_trait::async_trait]
impl DeferredAuthorization for Access {
    type Snapshot = u32;
    type Authorized = u32;
    type Error = OpeningError;

    fn standing_source(&self) -> &Arc<dyn AccountStanding> {
        &self.source
    }

    async fn require_caller_standing(&self, subject: &SubjectId) -> Result<(), OpeningError> {
        assert_eq!(subject.as_str(), "owner");
        self.local_checks.fetch_add(1, Ordering::SeqCst);
        self.effects.lock().unwrap().push("local");
        if self.refuse_local {
            return Err(OpeningError::Local);
        }
        Ok(())
    }

    async fn require_execution_active(&self) -> Result<(), OpeningError> {
        self.effects.lock().unwrap().push("execution");
        if self.refuse_execution {
            return Err(OpeningError::Execution);
        }
        Ok(())
    }

    async fn authorize_current_binding(
        &self,
        _: &CallerContext,
        _: &ResourceTarget,
        _: ResourceCapability,
    ) -> Result<u32, OpeningError> {
        self.bindings.fetch_add(1, Ordering::SeqCst);
        self.effects.lock().unwrap().push("binding");
        Err(OpeningError::Binding)
    }

    async fn opening_snapshot(&self, target: &ResourceTarget) -> Result<u32, OpeningError> {
        self.snapshots.fetch_add(1, Ordering::SeqCst);
        self.effects.lock().unwrap().push("snapshot");
        assert_eq!(
            *target,
            ResourceTarget::Agent {
                agent_id: AgentId("agent".into())
            }
        );
        if self.refuse_snapshot {
            return Err(OpeningError::Snapshot);
        }
        Ok(41)
    }

    async fn authorize_current_snapshot(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        target: &ResourceTarget,
        capability: ResourceCapability,
        purpose: AccessPurpose,
        snapshot: u32,
    ) -> Result<u32, OpeningError> {
        self.effects.lock().unwrap().push("authorize");
        assert_eq!(context.caller.subject.as_str(), "owner");
        assert_eq!(credential, Some("custody"));
        assert_eq!(
            *target,
            ResourceTarget::Agent {
                agent_id: AgentId("agent".into())
            }
        );
        assert_eq!(capability, ResourceCapability::ViewDetails);
        assert!(matches!(purpose, AccessPurpose::Read));
        assert_eq!(snapshot, 41);
        Ok(42)
    }
}

#[tokio::test]
async fn deferred_authorization_prefers_deferred_then_local_standing_before_snapshot() {
    let subject = SubjectId::new("owner");
    let context = CallerContext {
        credential_source: CredentialSource::Retained,
        caller: Caller::new(subject.clone(), Authorization::none()),
        credential: CredentialContext {
            subject: subject.clone(),
            credential_id: "credential".into(),
            issuer: "issuer".into(),
        },
        actor: ResourceActor::Human {
            subject: subject.clone(),
        },
        memberships: vec![],
    };
    for (denied, refuse_local, refuse_execution, refuse_snapshot, expected) in [
        (
            true,
            true,
            true,
            false,
            Err(OpeningError::Deferred(DeferredStandingRefusal::Erasing)),
        ),
        (
            true,
            false,
            false,
            false,
            Err(OpeningError::Deferred(DeferredStandingRefusal::Erasing)),
        ),
        (false, true, false, false, Err(OpeningError::Local)),
        (false, false, true, false, Err(OpeningError::Execution)),
        (false, false, false, true, Err(OpeningError::Snapshot)),
        (false, false, false, false, Ok(42)),
    ] {
        let source: Arc<dyn AccountStanding> = Arc::new(Standing {
            calls: AtomicUsize::new(0),
            erasing: Ok(denied),
        });
        let access = Access {
            source: Arc::new(Standing {
                calls: AtomicUsize::new(0),
                erasing: Ok(false),
            }),
            refuse_local,
            refuse_execution,
            refuse_snapshot,
            effects: Mutex::default(),
            local_checks: AtomicUsize::new(0),
            snapshots: AtomicUsize::new(0),
            bindings: AtomicUsize::new(0),
        };
        let (result, _) =
            scope_deferred_opening_standing(source, subject.clone(), Arc::default(), None, async {
                let deferred = claim_deferred_standing(&subject).unwrap();
                authorize_after_deferred_standing(
                    &access,
                    &context,
                    Some("custody"),
                    &ResourceTarget::Agent {
                        agent_id: AgentId("agent".into()),
                    },
                    ResourceCapability::ViewDetails,
                    AccessPurpose::Read,
                    deferred,
                )
                .await
            })
            .await;
        assert_eq!(result, expected);
        assert_eq!(access.local_checks.load(Ordering::SeqCst), 1);
        assert_eq!(
            access.snapshots.load(Ordering::SeqCst),
            usize::from(!refuse_execution)
        );
        assert_eq!(access.bindings.load(Ordering::SeqCst), 0);
        let effects = access.effects.lock().unwrap();
        let local = effects.iter().position(|&call| call == "local").unwrap();
        let execution = effects
            .iter()
            .position(|&call| call == "execution")
            .unwrap();
        let snapshot = effects.iter().position(|&call| call == "snapshot");
        if let Some(snapshot) = snapshot {
            assert!(execution < snapshot);
        }
        let authorized = effects.iter().position(|&call| call == "authorize");
        assert_eq!(authorized.is_some(), expected.is_ok());
        if let Some(authorized) = authorized {
            assert!(local < authorized);
            assert!(snapshot.unwrap() < authorized);
        }
    }
}

#[tokio::test]
async fn opening_uses_binding_without_snapshot_and_reuses_only_matching_standing() {
    let subject = SubjectId::new("owner");
    let context = CallerContext {
        credential_source: CredentialSource::Binding,
        caller: Caller::new(subject.clone(), Authorization::none()),
        credential: CredentialContext {
            subject: subject.clone(),
            credential_id: "binding".into(),
            issuer: "issuer".into(),
        },
        actor: ResourceActor::Api {
            subject: subject.clone(),
            delegation_id: None,
        },
        memberships: vec![],
    };
    let source: Arc<dyn AccountStanding> = Arc::new(Standing {
        calls: AtomicUsize::new(0),
        erasing: Ok(false),
    });
    for (matching, refuse_execution, expected, trace) in [
        (
            true,
            false,
            OpeningError::Binding,
            &["execution", "binding"][..],
        ),
        (true, true, OpeningError::Execution, &["execution"][..]),
        (false, true, OpeningError::Local, &["local"][..]),
    ] {
        let different: Arc<dyn AccountStanding> = Arc::new(Standing {
            calls: AtomicUsize::new(0),
            erasing: Ok(false),
        });
        let access = Access {
            source: if matching { source.clone() } else { different },
            refuse_local: true,
            refuse_execution,
            refuse_snapshot: true,
            effects: Mutex::default(),
            local_checks: AtomicUsize::new(0),
            snapshots: AtomicUsize::new(0),
            bindings: AtomicUsize::new(0),
        };
        let (result, _) = scope_deferred_opening_standing(
            source.clone(),
            subject.clone(),
            Arc::default(),
            None,
            async {
                let deferred = claim_deferred_standing(&subject).unwrap();
                authorize_after_deferred_standing(
                    &access,
                    &context,
                    None,
                    &ResourceTarget::Agent {
                        agent_id: AgentId("agent".into()),
                    },
                    ResourceCapability::ViewDetails,
                    AccessPurpose::Read,
                    deferred,
                )
                .await
            },
        )
        .await;
        assert_eq!(result, Err(expected));
        assert_eq!(*access.effects.lock().unwrap(), trace);
    }
}

use cma_core_store::transaction_terminal::guarded::{
    admitted_permit_id, admitted_permit_id_for_member, scope_permits_for_test, TERMINAL_CLEANUP,
};
use cma_core_store::transaction_terminal::terminal_rules::{command_outcome, CommandOutcome};
use cma_core_store::transaction_terminal::{
    join_cleanup, session_has_mismatched_member_permit, session_is_admitted_for,
    AdmittedTransaction, GuardedSession, QuarantineCapacity, QuarantinedSession, SessionPermit,
};
use mongodb::{bson::doc, error::Error, options::ClientOptions, Client, ClientSession};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};
use std::time::Duration;

pub(super) struct Permit {
    member: &'static str,
    number: u64,
    released: Arc<AtomicUsize>,
}

impl SessionPermit for Permit {
    fn member(&self) -> &str {
        self.member
    }

    fn diagnostic_id(&self) -> Option<u64> {
        Some(self.number)
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        self.released.fetch_add(1, Ordering::SeqCst);
    }
}

pub(super) fn permit(member: &'static str, number: u64) -> (Permit, Arc<AtomicUsize>) {
    let released = Arc::new(AtomicUsize::new(0));
    let permit = Permit {
        member,
        number,
        released: Arc::clone(&released),
    };
    (permit, released)
}

async fn unreachable_options() -> ClientOptions {
    let mut options = ClientOptions::parse("mongodb://127.0.0.1:1").await.unwrap();
    options.server_selection_timeout = Some(Duration::from_millis(20));
    options
}

async fn local_session() -> ClientSession {
    Client::with_options(unreachable_options().await)
        .unwrap()
        .start_session()
        .await
        .unwrap()
}

async fn cleanups_after(operation: impl std::future::Future<Output = ()>) -> usize {
    let pending = Arc::new(Mutex::new(Vec::new()));
    TERMINAL_CLEANUP
        .scope(Arc::clone(&pending), operation)
        .await;
    let tasks = std::mem::take(&mut *pending.lock().unwrap());
    let count = tasks.len();
    for task in tasks {
        task.await.unwrap();
    }
    count
}

#[tokio::test]
async fn admission_names_only_its_own_session_and_members() {
    let session = doc! {"id": "admitted"};
    let other = doc! {"id": "other"};
    let permits = [permit("member-a", 7).0, permit("member-b", 8).0];
    scope_permits_for_test(session.clone(), &permits, async {
        assert_eq!(admitted_permit_id(&session), Some(7));
        assert_eq!(admitted_permit_id(&other), None);
        assert_eq!(admitted_permit_id_for_member(&session, "member-b"), Some(8));
        assert_eq!(admitted_permit_id_for_member(&session, "member-c"), None);
        assert_eq!(admitted_permit_id_for_member(&other, "member-b"), None);
        assert!(session_is_admitted_for(&session, "member-a"));
        assert!(!session_is_admitted_for(&session, "member-c"));
        assert!(!session_is_admitted_for(&other, "member-a"));
        assert!(session_has_mismatched_member_permit(&session, "member-c"));
        assert!(!session_has_mismatched_member_permit(&session, "member-a"));
        assert!(!session_has_mismatched_member_permit(&other, "member-c"));
    })
    .await;
    let nobody: [Permit; 0] = [];
    scope_permits_for_test(session.clone(), &nobody, async {
        assert_eq!(admitted_permit_id(&session), None);
        assert!(!session_has_mismatched_member_permit(&session, "member-a"));
    })
    .await;
    assert_eq!(admitted_permit_id(&session), None);
    assert!(!session_is_admitted_for(&session, "member-a"));
    assert!(!session_has_mismatched_member_permit(&session, "member-a"));
}

#[tokio::test]
async fn an_outer_owner_leaves_the_inner_guard_unarmed() {
    let session = local_session().await;
    let id = session.id().clone();
    let permits = [permit("member-a", 1).0];
    let covered = cleanups_after(scope_permits_for_test(id, &permits, async {
        drop(GuardedSession::new(session, true));
    }));
    assert_eq!(covered.await, 0);

    let armed = GuardedSession::new(local_session().await, true);
    assert_eq!(cleanups_after(async { drop(armed) }).await, 1);

    let unasked = GuardedSession::new(local_session().await, false);
    assert_eq!(cleanups_after(async { drop(unasked) }).await, 0);

    let released = GuardedSession::new(local_session().await, true);
    assert_eq!(cleanups_after(async { drop(released.disarm()) }).await, 0);
}

#[tokio::test]
async fn one_cleanup_starts_after_both_owners_release() {
    for guard_first in [true, false] {
        let session = GuardedSession::new(local_session().await, true);
        let (permit, released) = permit("member-a", 3);
        let guard = AdmittedTransaction::new(permit, &session);
        let count = cleanups_after(async {
            if guard_first {
                drop(guard);
                tokio::task::yield_now().await;
                assert_eq!(released.load(Ordering::SeqCst), 0);
                drop(session);
            } else {
                drop(session);
                tokio::task::yield_now().await;
                assert_eq!(released.load(Ordering::SeqCst), 0);
                drop(guard);
            }
        })
        .await;
        assert_eq!(count, 1);
        assert_eq!(released.load(Ordering::SeqCst), 1);
    }

    let session = GuardedSession::from(local_session().await);
    let (permit, released) = permit("member-a", 4);
    let guard = AdmittedTransaction::new(permit, &session);
    let count = cleanups_after(async {
        guard.disarm();
        drop(session);
    })
    .await;
    assert_eq!(count, 0);
    assert_eq!(released.load(Ordering::SeqCst), 1);
}

#[derive(Clone, Copy)]
enum Reply {
    Acknowledged,
    Refused,
    Silent,
}

async fn quarantine(reply: Reply) -> Arc<QuarantineCapacity> {
    let capacity = Arc::new(
        QuarantineCapacity::for_test_with_options(
            1,
            Duration::from_millis(50),
            unreachable_options().await,
        )
        .with_kill_hook_for_test(Arc::new(move |_client, _session| {
            Box::pin(async move {
                match reply {
                    Reply::Acknowledged => Ok(()),
                    Reply::Refused => Err(Error::custom("refused")),
                    Reply::Silent => std::future::pending().await,
                }
            })
        })),
    );
    let slot = capacity.try_reserve().unwrap();
    let epoch = capacity.checkout_client().unwrap();
    let session = epoch.client().start_session().await.unwrap();
    let (permit, released) = permit("member-a", 5);
    let guarded = AdmittedTransaction::with_permits_for_test(vec![permit], session.id().clone());
    join_cleanup(async {
        let (mut session, scope) =
            QuarantinedSession::with_admission(session, epoch, slot, Some(guarded));
        scope
            .run(async {
                session.arm();
                session.quarantine();
                assert_eq!(released.load(Ordering::SeqCst), 1);
            })
            .await;
    })
    .await;
    capacity
}

#[tokio::test]
async fn only_an_acknowledged_kill_keeps_the_client_epoch() {
    for (reply, rotations) in [
        (Reply::Acknowledged, 0),
        (Reply::Refused, 1),
        (Reply::Silent, 1),
    ] {
        let capacity = quarantine(reply).await;
        assert_eq!(capacity.epoch_rotations(), rotations);
        assert_eq!(capacity.available_slots(), 1);
        assert_eq!(capacity.retained_sessions(), 0);
        assert_eq!(capacity.active_cleanup_tasks(), 0);
        assert_eq!(capacity.peak_retained_sessions(), 1);
    }
}

#[tokio::test]
async fn busy_cleanup_slots_refuse_without_waiting() {
    let capacity = Arc::new(QuarantineCapacity::for_test_with_options(
        1,
        Duration::from_secs(1),
        unreachable_options().await,
    ));
    let slot = capacity.try_reserve().unwrap();
    assert!(capacity.is_saturated());
    assert!(capacity.try_reserve().is_err());
    drop(slot);
    assert!(!capacity.is_saturated());
    assert!(capacity.try_reserve().is_ok());
}

#[test]
fn command_outcomes_keep_the_recorded_labels() {
    assert!(matches!(
        command_outcome(false, Some(112)),
        CommandOutcome::Succeeded
    ));
    assert!(matches!(
        command_outcome(true, Some(112)),
        CommandOutcome::WriteConflict
    ));
    for code in [None, Some(11000), Some(251)] {
        assert!(matches!(
            command_outcome(true, code),
            CommandOutcome::DriverError
        ));
    }
}

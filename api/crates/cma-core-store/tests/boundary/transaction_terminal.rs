use cma_core_store::transaction_terminal::guarded::{
    admitted_permit_id, admitted_permit_id_for_member, TERMINAL_CLEANUP,
};
use cma_core_store::transaction_terminal::terminal_rules::{command_outcome, CommandOutcome};
use cma_core_store::transaction_terminal::{
    join_cleanup, session_has_mismatched_member_permit, session_is_admitted_for,
    with_member_permit_until_settled, AdmittedTransaction, GuardedSession, GuardedTerminal,
    QuarantineCapacity, QuarantinedSession, SessionPermit, TerminalSession,
};
use mongodb::{
    bson::{doc, Bson},
    options::ClientOptions,
    Client, ClientSession,
};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};
use std::time::Duration;

use super::played_server::{start, take};

struct Permit {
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

fn permit(member: &'static str, number: u64) -> (Permit, Arc<AtomicUsize>) {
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
    let guard = GuardedSession::from(local_session().await);
    let session = guard.id().clone();
    let other = doc! {"id": "other"};
    let permits = vec![permit("member-a", 7).0, permit("member-b", 8).0];
    let admission = AdmittedTransaction::with_permits(permits, &guard);
    admission
        .scope(async {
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
    admission.disarm();
    let nobody = AdmittedTransaction::with_permits(Vec::<Permit>::new(), &guard);
    nobody
        .scope(async {
            assert_eq!(admitted_permit_id(&session), None);
            assert!(!session_has_mismatched_member_permit(&session, "member-a"));
        })
        .await;
    nobody.disarm();
    assert_eq!(admitted_permit_id(&session), None);
    assert!(!session_is_admitted_for(&session, "member-a"));
    assert!(!session_has_mismatched_member_permit(&session, "member-a"));
}

#[tokio::test]
async fn an_outer_owner_leaves_the_inner_guard_unarmed() {
    let session = GuardedSession::from(local_session().await);
    let admission = AdmittedTransaction::new(permit("member-a", 1).0, &session);
    let covered = cleanups_after(admission.scope(async {
        drop(GuardedSession::new(session.disarm(), true));
    }));
    assert_eq!(covered.await, 0);
    admission.disarm();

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

#[tokio::test]
async fn settlement_controls_the_admission_lifetime() {
    let plain = local_session().await;
    let answer =
        with_member_permit_until_settled(None, async { 17 }, |_| panic!("no admission")).await;
    assert_eq!(answer, 17);
    for settled in [false, true] {
        let session = GuardedSession::from(local_session().await);
        let id = session.id().clone();
        let (permit, released) = permit("member-a", 11);
        let admission = AdmittedTransaction::new(permit, &session);
        let count = cleanups_after(async {
            let result = with_member_permit_until_settled(
                Some(admission),
                async {
                    assert!(session_is_admitted_for(&id, "member-a"));
                    assert!(!session_is_admitted_for(plain.id(), "member-a"));
                    settled
                },
                |result| *result,
            )
            .await;
            assert_eq!(result, settled);
            assert!(!session_is_admitted_for(&id, "member-a"));
            assert_eq!(released.load(Ordering::SeqCst), usize::from(settled));
            drop(session);
        })
        .await;
        assert_eq!(count, usize::from(!settled));
        assert_eq!(released.load(Ordering::SeqCst), 1);
    }
}

#[tokio::test]
async fn completed_terminal_commands_keep_the_original_session() {
    let (client, server) = start().await;
    let mut session = client.start_session().await.unwrap();
    let id = session.id().clone();
    let count = cleanups_after(async {
        for commit in [false, true] {
            session.start_transaction().await.unwrap();
            client
                .database("played")
                .collection::<mongodb::bson::Document>("rows")
                .insert_one(doc! {"_id": commit})
                .session(&mut session)
                .await
                .unwrap();
            let command = if commit {
                session.commit_guarded().await.unwrap();
                "commitTransaction"
            } else {
                session.abort_guarded().await.unwrap();
                "abortTransaction"
            };
            assert_eq!(session.id(), &id);
            let commands = take(&server);
            assert_eq!(commands.len(), 2);
            assert!(commands[1].contains_key(command));
            assert_eq!(commands[1].get_document("lsid").unwrap(), &id);
        }
    })
    .await;
    assert_eq!(count, 0);
    assert!(take(&server).is_empty());
}

#[tokio::test]
async fn a_cancelled_terminal_guard_replaces_only_the_uncovered_session() {
    struct OrderedPermit {
        member: &'static str,
        number: u64,
        drops: Arc<Mutex<Vec<u64>>>,
    }
    impl SessionPermit for OrderedPermit {
        fn member(&self) -> &str {
            self.member
        }

        fn diagnostic_id(&self) -> Option<u64> {
            Some(self.number)
        }
    }
    impl Drop for OrderedPermit {
        fn drop(&mut self) {
            self.drops.lock().unwrap().push(self.number);
        }
    }

    let (client, server) = start().await;
    let capacity = Arc::new(QuarantineCapacity::with_fallback_client(client));
    for admitted in [false, true] {
        let slot = capacity.try_reserve().unwrap();
        let epoch = capacity.checkout_client().unwrap();
        let session = epoch.client().start_session().await.unwrap();
        let id = session.id().clone();
        let mut other = epoch.client().start_session().await.unwrap();
        let other_id = other.id().clone();
        let session = GuardedSession::from(session);
        let drops = Arc::new(Mutex::new(Vec::new()));
        let admission = admitted.then(|| {
            let permits = [("member-a", 7), ("member-b", 9)]
                .map(|(member, number)| OrderedPermit {
                    member,
                    number,
                    drops: Arc::clone(&drops),
                })
                .into_iter()
                .collect();
            AdmittedTransaction::with_permits(permits, &session)
        });
        let (mut owner, scope) =
            QuarantinedSession::with_admission(session.disarm(), epoch, slot, admission);
        let count = cleanups_after(scope.run(async {
            assert!(drops.lock().unwrap().is_empty());
            assert_eq!(session_is_admitted_for(&id, "member-a"), admitted);
            assert_eq!(admitted_permit_id(&id), admitted.then_some(7));
            assert_eq!(
                admitted_permit_id_for_member(&id, "member-b"),
                admitted.then_some(9),
            );
            assert!(!session_is_admitted_for(&other_id, "member-a"));
            let covered = TerminalSession::borrow(owner.as_mut()).await.unwrap();
            assert!(covered.spare().is_none());
            drop(covered);
            assert_eq!(owner.as_mut().id(), &id);
            let uncovered = TerminalSession::borrow(&mut other).await.unwrap();
            let spare = uncovered.spare().as_ref().unwrap().id().clone();
            drop(uncovered);
            assert_eq!(other.id(), &spare);
            assert_ne!(other.id(), &other_id);
        }))
        .await;
        assert_eq!(count, 1);
        let commands = take(&server);
        assert_eq!(commands.len(), 1);
        assert_eq!(
            commands[0].get_array("killSessions").unwrap(),
            &[Bson::Document(other_id)]
        );
        assert!(!session_is_admitted_for(&id, "member-a"));
        let outside = TerminalSession::borrow(owner.as_mut()).await.unwrap();
        assert!(outside.spare().is_some());
        outside.disarm();
        assert!(drops.lock().unwrap().is_empty());
        drop(owner);
        let expected: &[u64] = if admitted { &[7, 9] } else { &[] };
        assert_eq!(drops.lock().unwrap().as_slice(), expected);
    }
}

#[tokio::test]
async fn a_terminal_cleanup_ends_the_original_session_once() {
    let (client, server) = start().await;
    let session = client.start_session().await.unwrap();
    let id = session.id().clone();
    let session = GuardedSession::new(session, true);
    let (first, released_first) = permit("member-a", 17);
    let (second, released_second) = permit("member-b", 19);
    let admission = AdmittedTransaction::with_permits(vec![first, second], &session);
    let count = cleanups_after(async {
        drop(session);
        assert_eq!(released_first.load(Ordering::SeqCst), 0);
        assert_eq!(released_second.load(Ordering::SeqCst), 0);
        assert!(take(&server).is_empty());
        drop(admission);
    })
    .await;
    assert_eq!(count, 1);
    let commands = take(&server);
    assert_eq!(commands.len(), 1);
    assert_eq!(
        commands[0].get_array("killSessions").unwrap(),
        &[Bson::Document(id)]
    );
    assert_eq!(released_first.load(Ordering::SeqCst), 1);
    assert_eq!(released_second.load(Ordering::SeqCst), 1);
}

#[derive(Clone, Copy)]
enum Reply {
    Acknowledged,
    Refused,
    Silent,
}

async fn quarantine(reply: Reply) -> Arc<QuarantineCapacity> {
    let (options, server) = super::played_server::options().await;
    server.lock().unwrap().kills.push_back(match reply {
        Reply::Acknowledged => Some(doc! {"ok": 1}),
        Reply::Refused => Some(super::played_server::refused()),
        Reply::Silent => None,
    });
    let capacity = Arc::new(QuarantineCapacity::with_limits(
        1,
        Duration::from_millis(250),
        options,
    ));
    let slot = capacity.try_reserve().unwrap();
    let epoch = capacity.checkout_client().unwrap();
    let session = epoch.client().start_session().await.unwrap();
    let id = session.id().clone();
    let (permit, released) = permit("member-a", 5);
    let session = GuardedSession::from(session);
    let guarded = AdmittedTransaction::new(permit, &session);
    join_cleanup(async {
        let (mut session, scope) =
            QuarantinedSession::with_admission(session.disarm(), epoch, slot, Some(guarded));
        scope
            .run(async {
                session.arm();
                session.quarantine();
                assert_eq!(released.load(Ordering::SeqCst), 1);
            })
            .await;
    })
    .await;
    let commands = take(&server);
    assert_eq!(commands.len(), 1);
    assert_eq!(
        commands[0].get_array("killSessions").unwrap(),
        &[Bson::Document(id)]
    );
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
        assert_eq!(capacity.retired_clients(), rotations);
        assert_eq!(capacity.available_slots(), 1);
        assert_eq!(capacity.retained_sessions(), 0);
        assert_eq!(capacity.active_cleanup_tasks(), 0);
        assert_eq!(capacity.peak_retained_sessions(), 1);
    }
}

#[tokio::test]
async fn ambiguous_cleanup_retires_the_epoch_before_releasing_admission() {
    struct Admission {
        capacity: Arc<QuarantineCapacity>,
        original_epoch: u64,
        released: Arc<AtomicUsize>,
    }

    impl SessionPermit for Admission {
        fn member(&self) -> &str {
            "member-a"
        }

        fn diagnostic_id(&self) -> Option<u64> {
            Some(19)
        }
    }

    impl Drop for Admission {
        fn drop(&mut self) {
            assert_ne!(self.capacity.current_epoch(), Some(self.original_epoch));
            assert_eq!(self.capacity.epoch_rotations(), 1);
            assert_eq!(self.capacity.available_slots(), 0);
            self.released.fetch_add(1, Ordering::SeqCst);
        }
    }

    let (options, server) = super::played_server::options().await;
    server
        .lock()
        .unwrap()
        .kills
        .push_back(Some(super::played_server::refused()));
    let capacity = Arc::new(QuarantineCapacity::with_limits(
        1,
        Duration::from_millis(250),
        options,
    ));
    let epoch = capacity.checkout_client().unwrap();
    let held_epoch = Arc::clone(&epoch);
    let slot = capacity.try_reserve().unwrap();
    let session = GuardedSession::from(epoch.client().start_session().await.unwrap());
    let original_id = session.id().clone();
    let released = Arc::new(AtomicUsize::new(0));
    let admission = AdmittedTransaction::new(
        Admission {
            capacity: Arc::clone(&capacity),
            original_epoch: epoch.epoch(),
            released: Arc::clone(&released),
        },
        &session,
    );
    let (mut owned, scope) =
        QuarantinedSession::with_admission(session.disarm(), epoch, slot, Some(admission));
    join_cleanup(scope.run(async {
        owned.arm();
        drop(owned);
        assert_eq!(released.load(Ordering::SeqCst), 0);
    }))
    .await;

    assert_eq!(released.load(Ordering::SeqCst), 1);
    assert_eq!(capacity.available_slots(), 1);
    assert_eq!(capacity.retired_clients(), 0);
    let probe_one = held_epoch.client().start_session().await.unwrap();
    let probe_two = held_epoch.client().start_session().await.unwrap();
    assert_ne!(probe_one.id(), &original_id);
    assert_ne!(probe_two.id(), &original_id);
    drop((probe_one, probe_two));
    drop(held_epoch);
    assert_eq!(capacity.retired_clients(), 1);
    let commands = take(&server);
    assert_eq!(commands.len(), 1);
    assert_eq!(
        commands[0].get_array("killSessions").unwrap(),
        &[Bson::Document(original_id)],
    );
}

#[tokio::test]
async fn unavailable_cleanup_runtime_retires_the_original_epoch() {
    let (options, server) = super::played_server::options().await;
    let capacity = Arc::new(QuarantineCapacity::with_limits(
        1,
        Duration::from_millis(250),
        options,
    ));
    let slot = capacity.try_reserve().unwrap();
    let epoch = capacity.checkout_client().unwrap();
    let original = epoch.epoch();
    let session = epoch.client().start_session().await.unwrap();
    let (mut held, _) = QuarantinedSession::new(session, epoch, slot);
    held.arm();

    std::thread::spawn(move || {
        assert!(tokio::runtime::Handle::try_current()
            .unwrap_err()
            .is_missing_context());
        drop(held);
    })
    .join()
    .unwrap();

    assert!(take(&server).is_empty());
    assert_eq!(capacity.epoch_rotations(), 1);
    assert_eq!(capacity.available_slots(), 1);
    assert_eq!(capacity.active_cleanup_tasks(), 0);
    assert_eq!(capacity.current_epoch(), None);
    assert_eq!(capacity.checkout_client().unwrap().epoch(), original + 1);
}

#[tokio::test]
async fn dropping_an_armed_quarantine_ends_only_its_session() {
    let (client, server) = start().await;
    let capacity = Arc::new(QuarantineCapacity::with_fallback_client(client));
    let mut count = 0;
    for armed in [false, true] {
        let slot = capacity.try_reserve().unwrap();
        let epoch = capacity.checkout_client().unwrap();
        let session = epoch.client().start_session().await.unwrap();
        let id = session.id().clone();
        let (permit, released) = permit("member-a", 23);
        let session = GuardedSession::from(session);
        let admission = AdmittedTransaction::new(permit, &session);
        let (mut session, scope) =
            QuarantinedSession::with_admission(session.disarm(), epoch, slot, Some(admission));
        count += cleanups_after(scope.run(async {
            if armed {
                session.arm();
            }
            drop(session);
            assert_eq!(released.load(Ordering::SeqCst), usize::from(!armed));
        }))
        .await;
        let commands = take(&server);
        if armed {
            assert_eq!(commands.len(), 1);
            assert_eq!(
                commands[0].get_array("killSessions").unwrap(),
                &[Bson::Document(id)]
            );
        } else {
            assert!(commands.is_empty());
        }
        assert_eq!(released.load(Ordering::SeqCst), 1);
        assert_eq!(capacity.retained_sessions(), 0);
        assert_eq!(capacity.active_cleanup_tasks(), 0);
    }
    assert_eq!(count, 1);
    assert_eq!(capacity.epoch_rotations(), 0);
}

#[tokio::test]
async fn a_quarantine_refuses_zero_and_keeps_the_supplied_capacity() {
    let options = unreachable_options().await;
    let zero = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        QuarantineCapacity::with_limits(0, Duration::from_secs(1), options)
    }));
    let panic = zero.err().expect("zero capacity is refused");
    assert_eq!(
        panic.downcast_ref::<&'static str>(),
        Some(&"quarantine capacity must be non-zero")
    );
    for (slots, deadline) in [
        (65, Duration::from_nanos(1)),
        (1, Duration::ZERO),
        (1, Duration::from_secs(10) + Duration::from_nanos(1)),
        (1, Duration::MAX),
    ] {
        let options = unreachable_options().await;
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            QuarantineCapacity::with_limits(slots, deadline, options)
        }))
        .is_err());
    }
    for (slots, deadline) in [(1, Duration::from_nanos(1)), (64, Duration::from_secs(10))] {
        let capacity =
            QuarantineCapacity::with_limits(slots, deadline, unreachable_options().await);
        assert_eq!(capacity.available_slots(), slots);
        assert!(!capacity.is_saturated());
    }
    let default = QuarantineCapacity::with_options(unreachable_options().await);
    assert_eq!(default.available_slots(), 64);
    assert!(!default.is_saturated());
    let capacity = Arc::new(QuarantineCapacity::with_limits(
        3,
        Duration::from_secs(1),
        unreachable_options().await,
    ));
    let mut reservations = Vec::new();
    for available in [3, 2, 1] {
        assert_eq!(capacity.available_slots(), available);
        assert!(!capacity.is_saturated());
        reservations.push(capacity.try_reserve().unwrap());
    }
    assert_eq!(capacity.available_slots(), 0);
    assert!(capacity.is_saturated());
    assert!(capacity.try_reserve().is_err());
    drop(reservations.pop());
    assert_eq!(capacity.available_slots(), 1);
    assert!(!capacity.is_saturated());
}

#[tokio::test]
async fn busy_cleanup_slots_refuse_without_waiting() {
    let capacity = Arc::new(QuarantineCapacity::with_limits(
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

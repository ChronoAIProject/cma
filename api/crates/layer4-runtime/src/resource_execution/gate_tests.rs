use std::{sync::TryLockError, time::Duration};

use super::*;

struct TestClock<F>(F);

impl<F: Fn() -> ProtocolResult<u64> + Send + Sync> Clock for TestClock<F> {
    fn tick_ms(&self) -> ProtocolResult<u64> {
        (self.0)()
    }
}

#[test]
fn execution_deadline_is_sampled_under_the_release_lock() {
    let gate = Gate::new(10, false);
    let clock = TestClock(|| {
        assert!(matches!(gate.0.try_lock(), Err(TryLockError::WouldBlock)));
        Ok(10)
    });
    let owner_deadline = Instant::now() + Duration::from_secs(60);

    assert_eq!(
        gate.enter(&clock, owner_deadline, true, |_| panic!(
            "expired execution released"
        )),
        Err(ProtocolError::Expired),
    );
    assert!(gate.never_entered());
}

#[tokio::test(start_paused = true)]
async fn owner_expiring_before_release_cannot_enter() {
    let gate = Gate::new(10, false);
    let owner_lease = Duration::from_secs(1);
    let owner_deadline = Instant::now() + owner_lease;

    let (result, gate) = tokio::task::spawn_blocking(move || {
        assert!(Instant::now() < owner_deadline);
        // Advance owner time at the final execution clock check, after the
        // caller could have sampled the owner permit and before native release.
        let clock = TestClock(|| {
            tokio::runtime::Handle::current().block_on(tokio::time::advance(owner_lease));
            Ok(9)
        });
        let result = gate.enter(&clock, owner_deadline, true, |_| {
            panic!("expired owner released")
        });
        (result, gate)
    })
    .await
    .unwrap();

    assert_eq!(result, Err(ProtocolError::AudienceMismatch));
    assert!(gate.never_entered());
}

#[test]
fn clock_failure_permanently_closes_the_gate() {
    let gate = Gate::new(10, false);
    let owner_deadline = Instant::now() + Duration::from_secs(60);
    assert_eq!(
        gate.enter(
            &TestClock(|| Err(ProtocolError::Unavailable)),
            owner_deadline,
            true,
            |_| { panic!("execution released without a clock") }
        ),
        Err(ProtocolError::Unavailable),
    );
    assert_eq!(
        gate.enter(&TestClock(|| Ok(9)), owner_deadline, true, |_| panic!(
            "closed gate reopened"
        )),
        Err(ProtocolError::Expired),
    );
    assert!(gate.never_entered());
}

#[test]
fn valid_release_consumes_the_permit_once() {
    let gate = Gate::new(10, false);
    let clock = TestClock(|| Ok(9));
    let owner_deadline = Instant::now() + Duration::from_secs(60);

    assert_eq!(gate.enter(&clock, owner_deadline, true, |_| Ok(())), Ok(()));
    assert_eq!(
        gate.enter(&clock, owner_deadline, true, |_| panic!(
            "execution released twice"
        )),
        Err(ProtocolError::Unknown),
    );
}

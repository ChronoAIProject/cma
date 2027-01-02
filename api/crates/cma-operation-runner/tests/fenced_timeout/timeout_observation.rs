use cma_operation_runner::fenced_timeout::timeout_observation_rules::{
    custody_clock, timed_effect, CustodyClock, TimedEffect,
};

#[test]
fn timed_out_effect_requests_a_fresh_observation() {
    assert_eq!(timed_effect::<_, u8>(Ok(7u16), 9, 10), TimedEffect::Observed(7));
    assert_eq!(timed_effect::<u16, _>(Err(1u8), 9, 10), TimedEffect::LookAgain);
    assert_eq!(timed_effect::<u16, _>(Err(1u8), 10, 10), TimedEffect::Deadline);
}

#[test]
fn unreadable_clock_does_not_expire_custody() {
    assert_eq!(custody_clock(Err(7u8), 10), CustodyClock::LookAgain);
    assert_eq!(custody_clock::<u8>(Ok(9), 10), CustodyClock::Wait(1));
    assert_eq!(custody_clock::<u8>(Ok(10), 10), CustodyClock::Expired);
    assert_eq!(custody_clock::<u8>(Ok(11), 10), CustodyClock::Expired);
    assert_eq!(
        custody_clock::<u8>(Ok(i64::MIN), i64::MAX),
        CustodyClock::Wait(i64::MAX as u64)
    );
}

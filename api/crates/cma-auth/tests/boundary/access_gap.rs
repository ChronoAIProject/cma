use cma_auth::access_gap::*;

#[test]
fn only_one_renewal_before_reservation() {
    for enabled in [false, true] {
        for renewed in [false, true] {
            assert_eq!(key_step(enabled, None, renewed), KeyStep::Wait);
            for status in [0, 200, 400, 401, 402, 403, 404, 429, 500, u16::MAX] {
                let expected = match (enabled, status, renewed) {
                    (true, 401, false) => KeyStep::Renew,
                    (true, 401, true) => KeyStep::Wait,
                    _ => KeyStep::Existing,
                };
                assert_eq!(key_step(enabled, Some(status), renewed), expected);
            }
        }
    }
}

#[test]
fn press_requires_a_person_and_session() {
    for mask in 0..64 {
        let [person, session, enabled, working, renewable, attempted] =
            [1, 2, 4, 8, 16, 32].map(|bit| mask & bit != 0);
        let expected = match (person && session, enabled, renewable && !attempted, working) {
            (false, _, _, _) => PressStep::Refuse,
            (_, false, _, _) => PressStep::Unavailable,
            (_, _, true, _) => PressStep::Renew,
            (_, _, _, false) => PressStep::Fetch,
            _ => PressStep::Wake,
        };
        assert_eq!(
            press_step(person, session, enabled, working, renewable, attempted),
            expected
        );
    }
}

#[test]
fn only_a_waiting_deadline_times_out() {
    for waiting in [false, true] {
        for missing in [false, true] {
            for deadline in [false, true] {
                let expected = match (waiting, missing, deadline) {
                    (_, true, _) => AccessEnd::MissingService,
                    (true, false, true) => AccessEnd::TimedOut,
                    _ => AccessEnd::Ordinary,
                };
                assert_eq!(access_end(waiting, missing, deadline), expected);
            }
        }
    }
}

#[test]
fn only_one_generation_of_the_same_handle() {
    for mask in 0..8 {
        let [owner, incarnation, handle] = [1, 2, 4].map(|bit| mask & bit != 0);
        for before in [0_u64, 1, 3, u64::MAX - 1, u64::MAX] {
            for after in [0, 1, 2, 3, 4, 5, u64::MAX - 1, u64::MAX] {
                assert_eq!(
                    recheck_handle(owner, incarnation, handle, before, after),
                    mask == 7 && before.checked_add(1) == Some(after)
                );
            }
        }
    }
}

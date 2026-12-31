use cma_trigger::rules::WorkerLaunchAuthority::{SandboxCreator, Visitor};
use cma_trigger::visitor_quota_rules::{
    visitor_charge_result, visitor_quota_counter, visitor_quota_day, visitor_quota_required,
    VisitorChargeDecision::{AtLimit, Charge, Corrupt},
    VisitorQuotaDay,
};

#[test]
fn visitor_quota_preserves_counter_bounds_and_daily_limit() {
    assert!(visitor_quota_required(Visitor));
    assert!(!visitor_quota_required(SandboxCreator));
    assert_eq!(visitor_quota_counter(None), Some(0));
    assert_eq!(visitor_quota_counter(Some(0)), Some(0));
    assert_eq!(
        visitor_quota_counter(Some(i64::from(u32::MAX))),
        Some(u32::MAX)
    );
    assert_eq!(visitor_quota_counter(Some(i64::from(u32::MAX) + 1)), None);
    assert_eq!(visitor_quota_counter(Some(-1)), None);

    assert_eq!(
        visitor_quota_day(86_399),
        Some(VisitorQuotaDay {
            day: 0,
            start: 0,
            reset: 86_400,
            expires: 172_800
        }),
    );
    assert_eq!(
        visitor_quota_day(86_400),
        Some(VisitorQuotaDay {
            day: 1,
            start: 86_400,
            reset: 172_800,
            expires: 259_200
        }),
    );
    assert!(visitor_quota_day(253_402_300_799).is_some());
    assert_eq!(visitor_quota_day(u64::MAX), None);

    assert_eq!(visitor_charge_result(Some(-1), u64::MAX, 0), Corrupt);
    assert_eq!(visitor_charge_result(None, 0, 0), AtLimit);
    assert_eq!(visitor_charge_result(Some(2), 5, 5), AtLimit);
    assert_eq!(visitor_charge_result(Some(i64::MAX), 0, u32::MAX), AtLimit);
    assert_eq!(
        visitor_charge_result(None, 5, 6),
        Charge {
            next: 6,
            exists: false
        }
    );
    assert_eq!(
        visitor_charge_result(Some(2), 5, 6),
        Charge {
            next: 6,
            exists: true
        }
    );
    assert_eq!(
        visitor_charge_result(Some(5), 2, 6),
        Charge {
            next: 6,
            exists: true
        }
    );
    assert_eq!(
        visitor_charge_result(None, u64::from(u32::MAX) - 1, u32::MAX),
        Charge {
            next: u32::MAX,
            exists: false
        },
    );
}

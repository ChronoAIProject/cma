use cma_pools::{
    target_operation::*,
    warm_pool::{
        lease_fault, target_lease_step, LeaseFault, PoolOpKind, PoolOpLease, TargetLeaseStep,
        WarmPoolStatus,
    },
};

const KIND: PoolOpKind = PoolOpKind::ResizePool;
const LEASE_MS: i64 = 5_000;

fn lease() -> PoolOpLease {
    PoolOpLease::successor(None, "op".into(), KIND, "owner".into(), 0).unwrap()
}

fn asks<'a>(
    status: WarmPoolStatus,
    incumbent: Option<&'a PoolOpLease>,
    operation: &str,
    owner: &str,
    now: i64,
) -> TargetLeaseStep<'a> {
    target_lease_step(status, incumbent, operation.into(), KIND, owner.into(), now)
}

#[test]
fn an_on_demand_target_names_everything_it_needs() {
    type Change = fn(&mut ColdTargetRequest<'static>);
    let full = ColdTargetRequest {
        pool: "pool",
        image: "image",
        operation: "op",
        owner: "owner",
        idle_ttl_ms: None,
    };
    assert!(cold_target_request_complete(&full));
    let changes: [(&str, Change, bool); 9] = [
        ("pool", |request| request.pool = "", false),
        ("image", |request| request.image = "", false),
        ("blank image", |request| request.image = "\u{2003}\t", false),
        ("padded image", |request| request.image = " image ", true),
        ("operation", |request| request.operation = "", false),
        ("owner", |request| request.owner = "", false),
        ("negative", |request| request.idle_ttl_ms = Some(-1), false),
        ("zero", |request| request.idle_ttl_ms = Some(0), true),
        ("long", |request| request.idle_ttl_ms = Some(i64::MAX), true),
    ];
    for (case, change, complete) in changes {
        let mut request = full;
        change(&mut request);
        assert_eq!(cold_target_request_complete(&request), complete, "{case}");
    }
}

#[test]
fn only_a_serving_on_demand_target_is_used_again() {
    for status in WarmPoolStatus::ALL {
        let serves = match status {
            WarmPoolStatus::Preparing | WarmPoolStatus::Active => true,
            WarmPoolStatus::Draining | WarmPoolStatus::Removing | WarmPoolStatus::Retired => false,
        };
        assert_eq!(cold_target_reusable(status), serves, "{status:?}");
    }
}

#[test]
fn a_lease_request_names_pool_operation_and_member() {
    for (pool, operation, owner, complete) in [
        ("pool", "op", "owner", true),
        ("", "op", "owner", false),
        ("pool", "", "owner", false),
        ("pool", "op", "", false),
        ("", "", "", false),
    ] {
        assert_eq!(operation_names_complete(pool, operation, owner), complete);
    }
}

#[test]
fn a_live_lease_belongs_to_its_owner_alone() {
    let lease = lease();
    let end = lease.lease_until_ms;
    assert_eq!(end, LEASE_MS);
    for status in WarmPoolStatus::ALL {
        if status == WarmPoolStatus::Retired {
            continue;
        }
        for operation in ["op", "next"] {
            for now in [0, 1, end - 1] {
                let stranger = asks(status, Some(&lease), operation, "stranger", now);
                assert_eq!(
                    stranger,
                    TargetLeaseStep::Held,
                    "{status:?} {operation} {now}"
                );
                let TargetLeaseStep::Renew(renewed) =
                    asks(status, Some(&lease), operation, "owner", now)
                else {
                    panic!("the owner extends its lease at {now}");
                };
                assert_eq!(renewed.lease_until_ms, now + LEASE_MS);
                assert_eq!(renewed.op_id, "op");
                assert_eq!(renewed.op_fence, lease.op_fence);
            }
            // The clock of this read lies before the one that wrote the lease.
            assert_eq!(
                asks(status, Some(&lease), operation, "owner", -1),
                TargetLeaseStep::Keep(&lease)
            );
        }
    }
}

#[test]
fn an_expired_lease_goes_on_with_the_next_fence() {
    let lease = lease();
    for now in [lease.lease_until_ms, lease.lease_until_ms + 1, 1_000_000] {
        for (operation, owner) in [
            ("op", "owner"),
            ("op", "stranger"),
            ("next", "owner"),
            ("next", "stranger"),
        ] {
            let TargetLeaseStep::Install(next) =
                asks(WarmPoolStatus::Active, Some(&lease), operation, owner, now)
            else {
                panic!("{operation} {owner} {now}");
            };
            assert_eq!(next.op_id, operation);
            assert_eq!(next.owner_member, owner);
            assert_eq!(next.op_fence, lease.op_fence + 1);
            assert_eq!(next.lease_until_ms, now + LEASE_MS);
            // The same operation keeps the fence of its effects and its deadline.
            if operation == "op" {
                assert_eq!(next.originating_fence(), lease.op_fence);
                assert_eq!(next.deadline_at_ms, lease.deadline_at_ms);
            } else {
                assert_eq!(next.originating_fence(), next.op_fence);
            }
        }
    }
    let TargetLeaseStep::Install(first) = asks(WarmPoolStatus::Active, None, "op", "owner", 7)
    else {
        panic!("a free target gives the first lease");
    };
    assert_eq!((first.op_fence, first.owner_member.as_str()), (1, "owner"));
}

#[test]
fn a_retired_target_or_an_exhausted_lease_gives_no_work() {
    let lease = lease();
    for incumbent in [None, Some(&lease)] {
        for now in [0, lease.lease_until_ms, i64::MAX] {
            assert_eq!(
                asks(WarmPoolStatus::Retired, incumbent, "op", "owner", now),
                TargetLeaseStep::Ended
            );
        }
    }
    let late = i64::MAX;
    for (incumbent, operation, owner, fault, text) in [
        (
            None,
            "op",
            "owner",
            LeaseFault::Successor,
            "pool_op_successor",
        ),
        (
            Some(&lease),
            "next",
            "owner",
            LeaseFault::Successor,
            "pool_op_successor",
        ),
        (
            Some(&lease),
            "op",
            "owner",
            LeaseFault::Reacquire,
            "pool_op_reacquire",
        ),
        (
            Some(&lease),
            "op",
            "stranger",
            LeaseFault::TakeOver,
            "pool_op_takeover",
        ),
    ] {
        assert_eq!(
            asks(WarmPoolStatus::Active, incumbent, operation, owner, late),
            TargetLeaseStep::Impossible(fault)
        );
        assert_eq!(lease_fault(fault), text);
    }
}

#[test]
fn only_a_successful_last_observation_ends_the_lease() {
    for status in WarmPoolStatus::ALL {
        for (failed, last, ends) in [
            (false, true, true),
            (false, false, false),
            (true, true, false),
            (true, false, false),
        ] {
            let write = observation_write(failed, last, status);
            assert_eq!(write.ends_lease, ends, "{status:?} {failed} {last}");
            assert_eq!(
                write.advances_revision,
                ends && status != WarmPoolStatus::Draining,
                "{status:?} {failed} {last}"
            );
        }
    }
}

#[test]
fn an_observation_finishes_only_the_request_of_its_operation() {
    use FinishedRequest::{Named, Stored};
    for written in [false, true] {
        for named in [false, true] {
            for ends in [false, true] {
                for (operation, stored, own) in [
                    (Some("op"), Some("op"), true),
                    (Some("op"), Some("next"), false),
                    (Some("op"), None, false),
                    (None, Some("op"), false),
                    (None, None, false),
                ] {
                    let expected = match (written, named, ends && own) {
                        (false, _, _) => FinishedRequest::None,
                        (true, true, _) => Named,
                        (true, false, true) => Stored,
                        (true, false, false) => FinishedRequest::None,
                    };
                    assert_eq!(
                        finished_request(written, named, ends, operation, stored),
                        expected,
                        "{written} {named} {ends} {operation:?} {stored:?}"
                    );
                }
            }
        }
    }
}

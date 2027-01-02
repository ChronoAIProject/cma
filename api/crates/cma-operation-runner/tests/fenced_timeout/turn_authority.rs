use cma_operation_runner::fenced_timeout::turn_authority_rules::*;
use std::cell::RefCell;

#[test]
fn only_the_selected_live_authority_is_read() {
    let resource = TurnAuthority::Resource(17);
    let credit = TurnAuthority::CreditInterrupt(23);
    for authority in [&resource, &credit] {
        assert_eq!(
            current_turn_authority(authority, 0, |_| panic!(), |_| panic!(), "expired"),
            Err("expired")
        );
    }
    assert_eq!(
        current_turn_authority(&resource, 1, |value| {
            assert_eq!(*value, 17);
            Err("resource")
        }, |_| panic!(), "expired"),
        Err("resource")
    );
    assert_eq!(
        current_turn_authority(&credit, 1, |_| panic!(), |value| {
            assert_eq!(*value, 23);
            Err("credit")
        }, "expired"),
        Err("credit")
    );
    assert_eq!(current_turn_authority(&resource, 2, |_| Ok(()), |_| panic!(), "expired"), Ok(()));
    assert_eq!(current_turn_authority(&credit, 2, |_| panic!(), |_| Ok(()), "expired"), Ok(()));
}

#[test]
fn credit_window_requires_both_times_and_strict_order() {
    assert_eq!(credit_turn_window(Some(7), Some(8), true, "expired"), Ok(()));
    for (now, deadline) in [
        (None, Some(8)), (Some(7), None), (Some(8), Some(8)), (Some(9), Some(8)),
    ] {
        assert_eq!(credit_turn_window(now, deadline, false, "expired"), Err("expired"));
    }
}

#[test]
fn snapshot_rechecks_in_original_refusal_order() {
    let resource = TurnAuthority::Resource(17);
    let credit = TurnAuthority::CreditInterrupt(23);
    let check = |authority: &TurnAuthority<u32, u32>, stop: &str, expected, order: &[&str]| {
        let reads = RefCell::new(Vec::new());
        let read = |step: &'static str| {
            reads.borrow_mut().push(step);
            stop == step
        };
        let result = validate_turn_snapshot(
            authority,
            if read("current") { Err("expired") } else { Ok(()) },
            || {
                let mismatch = read("policy");
                let original = SnapshotPolicy { sandbox: "s", created_at: "old", revision: Some(7) };
                let observed = SnapshotPolicy {
                    sandbox: if stop == "sandbox" { "other" } else { "s" },
                    created_at: if stop == "creation" { "new" } else { "old" },
                    revision: if mismatch { Some(8) } else { Some(7) },
                };
                (original, observed)
            },
            || if read("observed") { Err("observed") } else { Ok(31) },
            || if read("original") { Err("original") } else { Ok(29) },
            |original, observed| {
                assert_eq!((original, observed), (29, 31));
                !read("scope")
            },
            || !read("ancestry"),
            |reservation| {
                assert_eq!(*reservation, 23);
                if read("target") { Err("target") } else { Ok(()) }
            },
            "conflict",
        );
        assert_eq!(result, expected);
        assert_eq!(&*reads.borrow(), order);
    };
    let order = ["current", "policy", "observed", "original", "scope", "ancestry", "target"];
    let errors = ["expired", "conflict", "observed", "original", "conflict", "conflict", "target"];
    for (index, step) in order.iter().enumerate() {
        check(&credit, step, Err(errors[index]), &order[..=index]);
    }
    for step in ["sandbox", "creation"] {
        check(&credit, step, Err("conflict"), &order[..2]);
    }
    check(&resource, "", Ok(()), &order[..6]);
    check(&credit, "", Ok(()), &order);
}

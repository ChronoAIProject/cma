use cma_sandbox_domain::work_lease_authority::{
    resolve_work_lease_lock, resolve_work_lease_read, validate_work_chain, work_deadline_is_live,
    work_lease_grant_accepted, work_parent_matches, work_renewal_uses_request_window,
    WorkParentIdentity,
};

#[test]
fn bounded_reads_preserve_timeout_error_absence_and_payload() {
    let observed = [
        (None, Err("read timed out")),
        (Some(Err("driver read failed")), Err("driver read failed")),
        (Some(Ok(None)), Err("record missing")),
        (Some(Ok(Some(37))), Ok(37)),
    ];
    for (input, expected) in observed {
        assert_eq!(
            resolve_work_lease_read(input, "read timed out", "record missing"),
            expected
        );
    }
}

#[test]
fn only_the_original_workspace_parent_and_owner_bind() {
    let claimed = WorkParentIdentity {
        sandbox_id: "sbx_original",
        owner: "owner",
    };
    assert!(work_parent_matches(Some(claimed), claimed));
    assert!(!work_parent_matches(None, claimed));
    assert!(!work_parent_matches(
        Some(claimed),
        WorkParentIdentity {
            sandbox_id: "sbx_other",
            ..claimed
        },
    ));
    assert!(!work_parent_matches(
        Some(claimed),
        WorkParentIdentity {
            owner: "other",
            ..claimed
        },
    ));
}

#[test]
fn scope_closure_and_exact_expiry_each_refuse() {
    assert!(work_deadline_is_live(false, 1));
    assert!(!work_deadline_is_live(false, 0));
    assert!(!work_deadline_is_live(true, 1));
    assert!(!work_deadline_is_live(true, 0));
}

#[test]
fn original_request_deadline_and_exact_maximum_bound_grants() {
    assert!(work_lease_grant_accepted(15_000_000_000, 1));
    assert!(!work_lease_grant_accepted(15_000_000_001, 1));
    assert!(!work_lease_grant_accepted(15_000_000_000, 0));
}

#[test]
fn renewal_cutoff_keeps_the_earlier_deadline_at_the_nanosecond() {
    assert!(!work_renewal_uses_request_window(2_999_999_999));
    assert!(!work_renewal_uses_request_window(3_000_000_000));
    assert!(work_renewal_uses_request_window(3_000_000_001));
}

#[test]
fn work_chain_defaults_to_empty_and_stops_on_the_first_failed_entry() {
    let observed = std::cell::RefCell::new(Vec::new());
    let check = |entries: &Vec<u8>, index: usize| {
        let entry = entries[index];
        observed.borrow_mut().push(entry);
        if entry == 0 {
            Ok(())
        } else {
            Err(entry)
        }
    };

    assert_eq!(validate_work_chain(None, check), Ok(Vec::new()));
    assert!(observed.borrow().is_empty());
    assert_eq!(
        validate_work_chain(Some(vec![0, 17, 23]), check),
        Err((1, 17))
    );
    assert_eq!(&*observed.borrow(), &[0, 17]);
    assert_eq!(validate_work_chain(Some(vec![0, 0]), check), Ok(vec![0, 0]));
    assert_eq!(&*observed.borrow(), &[0, 17, 0, 0]);
}

#[test]
fn poisoned_work_lease_lock_returns_only_the_authority_refusal() {
    assert_eq!(resolve_work_lease_lock(Ok::<_, u8>(37), 19), Ok(37));
    assert_eq!(resolve_work_lease_lock(Err::<u64, _>(11), 19), Err(19));
    assert_eq!(resolve_work_lease_lock(Err::<u64, _>(13), 19), Err(19));
}

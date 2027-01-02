use cma_operation_runner::fenced_timeout::create_home_store_rules::{
    create_home_release, create_rollback_debts, CreateBoundHome, CreateHomeRelease,
    CreateRollbackDebts,
};
use cma_sandbox_domain::lease::MajorOpKind::{ClaimPreparedSandbox, ProvisionSandbox};

#[test]
fn rollback_debt_retains_home_and_credential_custody_independently() {
    let plan = create_rollback_debts::<u64, u8>;
    for (managed, home) in [
        (true, None),
        (true, Some(41)),
        (false, None),
        (false, Some(41)),
    ] {
        assert_eq!(
            plan(managed, Ok(home)),
            Ok(CreateRollbackDebts {
                activate_credential_guard: managed,
                home
            })
        );
    }
    assert_eq!(plan(true, Err(17)), Err(17));
}

#[test]
fn rollback_retains_the_exact_home_debt_in_each_route() {
    let bound = |member| CreateBoundHome {
        receipt: 41,
        storage: ("ordinary", "generation"),
        member,
    };
    let plan = create_home_release::<u64, u64, u64>;
    use CreateHomeRelease::{
        Dispatched, MissingAuthority, MissingMember, None as Released, Reservation,
        RetainedCleanup, Storage,
    };
    assert_eq!(
        plan(ProvisionSandbox, true, Some(bound(None)), None),
        Released
    );
    assert_eq!(plan(ProvisionSandbox, false, None, None), Dispatched);
    assert_eq!(
        plan(ClaimPreparedSandbox, false, None, None),
        MissingAuthority
    );
    assert_eq!(
        plan(ClaimPreparedSandbox, false, None, Some((54, Some(73)))),
        RetainedCleanup(73)
    );
    assert_eq!(
        plan(ClaimPreparedSandbox, false, None, Some((54, None))),
        Reservation(54)
    );
    assert_eq!(
        plan(
            ProvisionSandbox,
            false,
            Some(bound(None)),
            Some((54, Some(73)))
        ),
        Storage {
            receipt: 41,
            allocation: "ordinary",
            uid: "generation"
        }
    );
    assert_eq!(
        plan(
            ClaimPreparedSandbox,
            false,
            Some(bound(Some((None, "member-uid")))),
            None
        ),
        MissingMember
    );
    assert_eq!(
        plan(
            ClaimPreparedSandbox,
            false,
            Some(bound(Some((Some("member"), "member-uid")))),
            None
        ),
        Storage {
            receipt: 41,
            allocation: "member",
            uid: "member-uid"
        }
    );
}

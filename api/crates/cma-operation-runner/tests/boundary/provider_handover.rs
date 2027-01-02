use cma_operation_runner::fenced_timeout::provision_provider_handover::{
    provision_provider_handover, CleanupComparison, ProviderHandover as Observation,
    ProviderHandoverAction as Action,
};
use cma_sandbox_domain::lease::MajorOpKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StoreFailure {
    Unavailable(u8),
    StaleCustody,
}

type Observed<'a> = Observation<'a, u32, u32, u64, u16, StoreFailure>;
type Step = Action<u32, u64, u16, StoreFailure>;

#[test]
fn retains_the_original_cleanup_and_read_order() {
    use MajorOpKind::{ClaimPreparedSandbox, ProvisionSandbox};
    let route = |value: Observed<'_>| -> Step {
        provision_provider_handover(value, |_| panic!("this stage does not compare values"))
    };

    assert_eq!(
        route(Observation::Begin {
            kind: ProvisionSandbox,
            detached: Some(21),
            prepared: Some(30),
        }),
        Action::CompareJournal(Some(21)),
    );
    assert_eq!(
        route(Observation::Begin {
            kind: ProvisionSandbox,
            detached: None,
            prepared: None,
        }),
        Action::CheckNativeHome,
    );
    assert_eq!(
        route(Observation::NativeHome(None)),
        Action::CompareJournal(None)
    );
    assert_eq!(
        route(Observation::NativeHome(Some(&7))),
        Action::ReadJournal
    );
    assert_eq!(
        route(Observation::Journaled(Ok(false))),
        Action::CompareJournal(None)
    );
    assert_eq!(route(Observation::Journaled(Ok(true))), Action::OpenClaim);
    assert_eq!(
        route(Observation::JournalOpened(Ok(77))),
        Action::ReadClaim(77)
    );
    assert_eq!(
        route(Observation::JournalOpened(Err(StoreFailure::StaleCustody))),
        Action::Refuse(StoreFailure::StaleCustody),
    );
    assert_eq!(
        route(Observation::Journaled(Err(StoreFailure::StaleCustody))),
        Action::Refuse(StoreFailure::StaleCustody),
    );
    for row in [None, Some(None)] {
        assert_eq!(
            route(Observation::Claim(Ok(row))),
            Action::CompareJournal(None)
        );
    }
    assert_eq!(
        route(Observation::Claim(Ok(Some(Some(22))))),
        Action::CompareJournal(Some(22)),
    );
    assert_eq!(
        route(Observation::Claim(Err(StoreFailure::Unavailable(5)))),
        Action::Refuse(StoreFailure::Unavailable(5)),
    );

    assert_eq!(
        route(Observation::Begin {
            kind: ClaimPreparedSandbox,
            detached: None,
            prepared: None,
        }),
        Action::Conflict,
    );
    assert_eq!(
        route(Observation::Begin {
            kind: ClaimPreparedSandbox,
            detached: None,
            prepared: Some(30),
        }),
        Action::ReadPrepared(30),
    );
    for stored in [None, Some(None)] {
        assert_eq!(
            route(Observation::Prepared {
                confirmed: 30,
                recorded: Ok((true, stored))
            }),
            Action::Pending,
        );
    }
    for engine in [false, true] {
        for (recorded, expected) in [
            (30, Action::CompareJournal(Some(30))),
            (31, Action::Pending),
        ] {
            let actual = provision_provider_handover::<u32, u32, u64, u16, StoreFailure>(
                Observation::Prepared {
                    confirmed: 30,
                    recorded: Ok((engine, Some(Some(recorded)))),
                },
                |pair| match pair {
                    CleanupComparison::PreparedEngine(left, right) => {
                        assert!(engine);
                        assert_eq!((*left, *right), (30, recorded));
                        left == right
                    }
                    CleanupComparison::PreparedLegacy(left, right) => {
                        assert!(!engine);
                        assert_eq!((*left, *right), (30, recorded));
                        left == right
                    }
                    CleanupComparison::Journal(..) => panic!("wrong provider comparison"),
                },
            );
            assert_eq!(actual, expected);
        }
    }
    let compare = |pair| match pair {
        CleanupComparison::Journal(proved, stored) => proved == stored,
        CleanupComparison::PreparedEngine(..) | CleanupComparison::PreparedLegacy(..) => {
            panic!("wrong checkpoint comparison")
        }
    };
    for (kind, proved, cleanup, expected) in [
        (ClaimPreparedSandbox, Some(&21), Some(22), Action::Pending),
        (
            ClaimPreparedSandbox,
            Some(&22),
            Some(22),
            Action::ReadStartup(Some(22)),
        ),
        (ProvisionSandbox, None, None, Action::Captured(None, None)),
        (ProvisionSandbox, None, Some(22), Action::Pending),
    ] {
        assert_eq!(
            provision_provider_handover::<u32, u32, u64, u16, StoreFailure>(
                Observation::Checkpoint {
                    kind,
                    journal: Some(proved),
                    cleanup
                },
                compare,
            ),
            expected,
        );
    }
    assert_eq!(
        route(Observation::Checkpoint {
            kind: ProvisionSandbox,
            journal: None,
            cleanup: Some(22)
        }),
        Action::Captured(Some(22), None),
    );
    assert_eq!(
        route(Observation::Startup(
            Some(30),
            Err(StoreFailure::StaleCustody)
        )),
        Action::Refuse(StoreFailure::StaleCustody),
    );
    assert_eq!(
        route(Observation::Startup(Some(30), Ok(91))),
        Action::Captured(Some(30), Some(91))
    );
}

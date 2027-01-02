use cma_operation_runner::fenced_timeout::receiver_composition_rules::{
    receiver_confirmation_plan, scoped_receiver_plan, ReceiverConfirmationObservation as Read,
    ReceiverConfirmationPlan as Acquire, ScopedReceiverObservation as Observe,
    ScopedReceiverPlan as Scope,
};

type Readback = Read<u8, u16, &'static str>;
type Scoped = Observe<u8, (u16, u64), &'static str>;

#[test]
fn confirmation_preserves_the_exact_cache_fresh_and_absent_paths() {
    assert_eq!(
        receiver_confirmation_plan(Readback::Prepared(false)),
        Acquire::ReadOrdinary
    );
    assert_eq!(
        receiver_confirmation_plan(Readback::Prepared(true)),
        Acquire::ReadPrepared
    );
    assert_eq!(
        receiver_confirmation_plan(Readback::Committed {
            prepared: false,
            observed: Ok(Some(7))
        }),
        Acquire::ReadInitial(7)
    );
    assert_eq!(
        receiver_confirmation_plan(Readback::Committed {
            prepared: true,
            observed: Ok(Some(7))
        }),
        Acquire::ReadFresh(7)
    );
    assert_eq!(
        receiver_confirmation_plan(Readback::Committed {
            prepared: false,
            observed: Ok(None)
        }),
        Acquire::Absent
    );
    assert_eq!(
        receiver_confirmation_plan(Readback::Initial {
            committed: 7,
            observed: Ok(None)
        }),
        Acquire::ReadFresh(7)
    );
    assert_eq!(
        receiver_confirmation_plan(Readback::Initial {
            committed: 7,
            observed: Ok(Some(11))
        }),
        Acquire::Confirmed(11, 7)
    );
    assert_eq!(
        receiver_confirmation_plan(Readback::Fresh {
            committed: 7,
            observed: Ok(Some(13))
        }),
        Acquire::Confirmed(13, 7)
    );
    assert_eq!(
        receiver_confirmation_plan(Readback::Fresh {
            committed: 7,
            observed: Ok(None)
        }),
        Acquire::Absent
    );
    assert_eq!(
        receiver_confirmation_plan(Readback::Initial {
            committed: 7,
            observed: Err("cache failed")
        }),
        Acquire::Failed("cache failed")
    );
}

#[test]
fn scoped_confirmation_binds_and_arms_only_the_prepared_path() {
    assert_eq!(scoped_receiver_plan(Scoped::Scope(None)), Scope::Absent);
    assert_eq!(
        scoped_receiver_plan(Scoped::Scope(Some(7))),
        Scope::ReadPrepared(7)
    );
    for prepared in [false, true] {
        assert_eq!(
            scoped_receiver_plan(Scoped::Prepared { scope: 7, prepared }),
            Scope::Confirm {
                scope: 7,
                bind_placement: prepared
            }
        );
        assert_eq!(
            scoped_receiver_plan(Scoped::Confirmed {
                scope: 7,
                prepared,
                observed: Ok(Some((23, 31)))
            }),
            Scope::Send {
                scope: 7,
                receiver: (23, 31),
                arm: prepared
            }
        );
        assert_eq!(
            scoped_receiver_plan(Scoped::Confirmed {
                scope: 7,
                prepared,
                observed: Ok(None)
            }),
            Scope::Absent
        );
        assert_eq!(
            scoped_receiver_plan(Scoped::Confirmed {
                scope: 7,
                prepared,
                observed: Err("binding failed")
            }),
            Scope::Failed("binding failed")
        );
    }
}

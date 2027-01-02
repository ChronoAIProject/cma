use cma_core_store::retirement_slot_rules::*;
use cma_sandbox_domain::lease::MajorOpKind;

#[test]
fn release_origin_selects_fresh_retained_legacy_and_refused_sources() {
    use SlotField::*;
    use SlotOriginSource::*;
    let select = |released, origin, ack, status, lease| {
        retirement_slot_source::<u8, u8, u8>(released, origin, ack, status, lease)
    };
    assert!(matches!(
        select(Missing, Missing, false, Err(1), Null),
        Fresh
    ));
    assert!(matches!(
        select(Value(false), Missing, true, Ok("failed"), Missing),
        Refused
    ));
    assert!(matches!(
        select(Value(true), Value(2), true, Err(1), Value(4)),
        Stored(2)
    ));
    assert!(matches!(
        select(Value(true), Missing, false, Ok("failed"), Value(4)),
        LegacyLease(4)
    ));
    assert!(matches!(
        select(Value(true), Missing, false, Ok("failed"), WrongType),
        LegacyCounter
    ));
    assert!(matches!(
        select(Value(true), Null, false, Ok("failed"), Value(4)),
        Refused
    ));
    assert!(matches!(
        select(Value(true), Missing, false, Ok("retiring"), Missing),
        Refused
    ));
}

#[test]
fn legacy_slot_counter_and_kind_require_original_authority() {
    assert_eq!(retirement_slot_previous(0), None);
    assert_eq!(retirement_slot_previous(1), None);
    assert_eq!(retirement_slot_previous(2), Some(1));
    assert_eq!(retirement_slot_previous(u64::MAX), Some(u64::MAX - 1));
    assert!(retirement_slot_lease_allowed(MajorOpKind::ProvisionSandbox));
    assert!(retirement_slot_lease_allowed(
        MajorOpKind::ClaimPreparedSandbox
    ));
    assert!(!retirement_slot_lease_allowed(MajorOpKind::RetireSandbox));
}

#[test]
fn slot_acknowledgement_preserves_exact_null_text_and_first_refusal() {
    use SlotField::*;
    use SlotOperation as Op;
    assert!(retirement_slot_operation_allowed(Op::Null));
    assert!(retirement_slot_operation_allowed(Op::Text(" original ")));
    assert!(!retirement_slot_operation_allowed(Op::Text("\u{a0}")));
    assert!(!retirement_slot_operation_allowed(Op::Text("original\n")));
    assert!(!retirement_slot_operation_allowed(Op::WrongType));
    let check = |operation, fence, ack| retirement_slot_ack::<u8>(operation, fence, ack);
    assert_eq!(
        check(Op::Text("same"), 4, Value((Op::Text("same"), Ok(4)))),
        Ok(true)
    );
    assert_eq!(
        check(Op::Text("same"), 4, Value((Op::Text("other"), Err(9)))),
        Ok(false)
    );
    assert_eq!(
        check(Op::Text("same"), 4, Value((Op::Text("same"), Err(9)))),
        Err(9)
    );
    assert_eq!(check(Op::Null, 4, Value((Op::Null, Ok(3)))), Ok(false));
    assert_eq!(check(Op::Null, 4, Value((Op::Missing, Ok(4)))), Ok(false));
    assert_eq!(check(Op::Null, 4, Value((Op::Null, Ok(4)))), Ok(true));
    assert_eq!(check(Op::Null, 0, Value((Op::Null, Err(7)))), Ok(false));
}

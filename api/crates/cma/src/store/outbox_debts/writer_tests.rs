use super::*;

#[test]
fn only_an_applied_sandbox_write_reserves() {
    assert!(reserved_on_sandbox(TransitionOutcome::Applied).is_ok());
    assert!(matches!(
        reserved_on_sandbox(TransitionOutcome::StaleFence),
        Err(WriterError::StaleFence)
    ));
    assert!(matches!(
        reserved_on_sandbox(TransitionOutcome::Superseded),
        Err(WriterError::Superseded)
    ));
}

#[test]
fn the_first_unfit_lease_field_refuses() {
    let row = |status: &str, kind: Bson, phase: Bson| {
        doc! {"status": status, "op_lease": {"op_kind": kind, "phase": phase}}
    };
    let require = |row: &Document| require_lease(row, &["creating"], &["provision"], "executing");
    assert!(require(&row("creating", "provision".into(), "executing".into())).is_ok());
    for other in [
        row("failed", "provision".into(), "executing".into()),
        row("creating", "retire".into(), "executing".into()),
        row("creating", "provision".into(), "rollback".into()),
        doc! {"status": "creating"},
    ] {
        assert!(matches!(require(&other), Err(WriterError::Superseded)));
    }
    // A damaged later field stays hidden behind the first refusal and is an error on its own.
    assert!(matches!(
        require(&row("failed", Bson::Null, Bson::Null)),
        Err(WriterError::Superseded)
    ));
    assert!(matches!(
        require(&row("creating", Bson::Null, "executing".into())),
        Err(WriterError::Invalid(_))
    ));
}

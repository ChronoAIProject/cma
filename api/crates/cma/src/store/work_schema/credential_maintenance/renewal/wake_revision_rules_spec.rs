verus! {
pub open spec fn stored_wake_revision_rule(field: WakeRevisionField, revision: Option<i64>) -> bool {
    match field {
        WakeRevisionField::Missing => revision == Some(0),
        WakeRevisionField::Signed(value) =>
            (revision is Some <==> value >= 0) && (revision is Some ==> revision->Some_0 == value),
        WakeRevisionField::WrongType => revision is None,
    }
}
}

verus! {

pub open spec fn command_receipt_identity_rule(
    expected: &str,
    observed: Option<&str>,
    current: bool,
) -> bool {
    current <==> (observed matches Some(value) && value@ == expected@)
}

pub open spec fn personal_command_review_rule(
    owner: &ResourceOwner,
    caller: &SubjectId,
    review: bool,
    visible: bool,
) -> bool {
    visible <==> review && (owner matches ResourceOwner::Person { subject } && subject.0@ == caller.0@)
}

pub open spec fn immutable_command_receipt_rule<Receipt>(
    original: &ImmutableCommandReceipt<'_, Receipt>,
    current: &ImmutableCommandReceipt<'_, Receipt>,
    same: bool,
) -> bool {
    same <==> *original.record == *current.record
        && original.key@ == current.key@
        && original.turn == current.turn
}

pub open spec fn concealed_command_read_stage_rule(
    reason: CommandReadFailure,
    stage: Option<&str>,
) -> bool {
    match stage {
        None => reason is Absent || reason is Forbidden,
        Some(label) => match reason {
            CommandReadFailure::Absent | CommandReadFailure::Forbidden => false,
            CommandReadFailure::Membership => label@ == "membership"@,
            CommandReadFailure::OtherAccess => label@ == "resource_access"@,
            CommandReadFailure::OtherCommand => label@ == "command_read"@,
        },
    }
}


pub open spec fn command_status_owner_rule(
    expected: &ResourceOwner,
    current: &ResourceOwner,
    same: bool,
) -> bool {
    same <==> match (expected, current) {
        (ResourceOwner::Person { subject: expected }, ResourceOwner::Person { subject: current })
        | (ResourceOwner::Organization { subject: expected }, ResourceOwner::Organization { subject: current }) =>
            expected.0@ == current.0@,
        _ => false,
    }
}

}

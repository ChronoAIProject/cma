verus! {

pub open spec fn export_strict_rule(ambiguous_count: usize) -> bool {
    ambiguous_count < 1
}

pub open spec fn export_name_rule(
    withheld: bool, present: bool, clean: bool, result: NameAction,
) -> bool {
    let conflict = present || !clean;
    match result {
        NameAction::Insert => !withheld && !conflict,
        NameAction::Withhold => !withheld && conflict,
        NameAction::KeepWithheld => withheld,
    }
}

}

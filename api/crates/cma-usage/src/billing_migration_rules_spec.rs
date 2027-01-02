verus! {

pub open spec fn billing_migration_exact_plan(arguments: &[String]) -> bool {
    arguments@.len() == 2
        && arguments@[0]@ == "--migration-plan"@
        && arguments@[1]@ == BILLING_AUTHORITY_MIGRATION@
}

pub open spec fn billing_migration_claimed(arguments: &[String]) -> bool {
    exists|index: int| 0 <= index < arguments@.len()
        && #[trigger] arguments@[index]@ == BILLING_AUTHORITY_MIGRATION@
}

pub open spec fn billing_migration_command_rule(
    arguments: &[String], command: BillingMigrationCommand,
) -> bool {
    let exact_plan = billing_migration_exact_plan(arguments);
    let claims_id = billing_migration_claimed(arguments);
    match command {
        BillingMigrationCommand::Unclaimed => !claims_id,
        BillingMigrationCommand::Plan => exact_plan,
        BillingMigrationCommand::Refused => claims_id && !exact_plan,
    }
}

}

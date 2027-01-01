//! Claim only the existing offline billing authority migration command.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("billing_migration_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const BILLING_AUTHORITY_MIGRATION: &str = "am-billing-authority-v1";

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BillingMigrationCommand {
    Unclaimed,
    Plan,
    Refused,
}

#[cfg_attr(verus_keep_ghost, verus_spec(command => ensures billing_migration_command_rule(arguments, command)))]
pub fn billing_migration_command(arguments: &[String]) -> BillingMigrationCommand {
    if arguments.len() == 2
        && arguments[0].as_str() == "--migration-plan"
        && arguments[1].as_str() == BILLING_AUTHORITY_MIGRATION
    {
        return BillingMigrationCommand::Plan;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= arguments.len(),
            !billing_migration_exact_plan(arguments),
            forall|previous: int| 0 <= previous < index as int ==>
                #[trigger] arguments@[previous]@ != BILLING_AUTHORITY_MIGRATION@,
        decreases arguments.len() - index,
    ))]
    while index < arguments.len() {
        if arguments[index].as_str() == BILLING_AUTHORITY_MIGRATION {
            #[cfg(verus_keep_ghost)]
            vstd::prelude::proof! {
                assert(arguments@[index as int]@ == BILLING_AUTHORITY_MIGRATION@);
                assert(billing_migration_claimed(arguments));
            }
            return BillingMigrationCommand::Refused;
        }
        index += 1;
    }
    BillingMigrationCommand::Unclaimed
}

use cma_usage::billing_migration_rules::*;
use vstd::prelude::*;

verus! {

fn check_billing_migration_routes() {
    let plan = vec!["--migration-plan".to_string(), "am-billing-authority-v1".to_string()];
    let apply = vec!["--migration-apply".to_string(), "am-billing-authority-v1".to_string()];
    let other = vec!["--migration-plan".to_string(), "other-migration".to_string()];
    let extra = vec!["--migration-plan".to_string(), "am-billing-authority-v1".to_string(), "extra".to_string()];
    let normal = billing_migration_command(plan.as_slice());
    let refused = billing_migration_command(apply.as_slice());
    let unclaimed = billing_migration_command(other.as_slice());
    let malformed = billing_migration_command(extra.as_slice());
    assert(refused is Refused); // checks billing_migration_command_rule as billing_migration_command with check_billing_migration_routes in billing_migration::only_the_exact_offline_plan_is_available
    assert(normal is Plan && unclaimed is Unclaimed && malformed is Refused);
}

}

use cma_usage::completeness_contract::{identity_valid, predecessor_valid, Statement};
use vstd::prelude::*;

verus! {

pub fn check_statement_identity(statement: &Statement)
    requires statement.schema_version == 2,
{
    let result = statement.validate();
    assert(result matches Err(reason) && reason@ == "invalid_statement_identity"@); // checks completeness_contract::statement_rule as statement_validate with check_statement_identity in completeness_contract::completeness_wire_shape_and_refusal_order
}

pub fn check_statement_predecessor(statement: &Statement)
    requires identity_valid(statement), statement.revision.0 == 2,
        statement.previous_statement_digest is None,
{
    let result = statement.validate();
    assert(result matches Err(reason) && reason@ == "invalid_statement_predecessor"@);
}

pub fn check_statement_minute_bound(statement: &Statement)
    requires identity_valid(statement), predecessor_valid(statement),
        statement.minute_start_ms.0 == u64::MAX,
{
    let result = statement.validate();
    assert(result matches Err(reason) && reason@ == "invalid_minute"@);
}

}

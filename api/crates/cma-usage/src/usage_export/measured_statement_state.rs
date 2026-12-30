use crate::completeness_contract::{Basis, Contribution, FactRef, Number, Position, Statement};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_statement_state_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_statement_data_rule(statement, contributions, revision, position, fact, result)
))]
pub fn measured_statement_data(
    mut statement: Statement,
    contributions: Vec<Contribution>,
    revision: u64,
    position: Position,
    fact: FactRef,
) -> Statement {
    statement.basis = Basis::Measured;
    statement.producer_hold = None;
    statement.measured_mapping_revision = Some(Number(revision));
    statement.positions.push(position);
    statement.facts = Vec::new();
    statement.facts.push(fact);
    statement.contributions = contributions;
    statement
}

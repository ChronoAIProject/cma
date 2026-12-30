use cma_usage::{
    completeness_contract::{Contribution, FactRef, Number, Position, Statement},
    measured_statement_data,
};
use vstd::prelude::*;

verus! {

fn check_measured_statement_data(
    before: Statement, contributions: Vec<Contribution>, position: Position, fact: FactRef,
) {
    let expected_positions = Ghost(before.positions@.push(position));
    let expected_facts = Ghost(seq![fact]);
    let expected_contributions = Ghost(contributions@);
    let after = measured_statement_data(before, contributions, 7, position, fact);
    assert(after.positions@ == expected_positions@); // checks measured_statement_data_rule as export_measured_statement_data with check_measured_statement_data in measured_usage::measured_staging_preserves_statement_coordinates
    assert(after.basis is Measured && after.measured_mapping_revision == Some(Number(7)));
    assert(after.producer_hold.is_none() && after.facts@ == expected_facts@
        && after.contributions@ == expected_contributions@);
}

}

use cma_core_store::lifecycle_transaction::publication_rules::{
    publication_write_failure, PublicationRow, PublicationWriteFailure,
};
use vstd::prelude::*;

verus! {
    pub fn a_duplicate_key_names_the_row_that_it_met() {
        let aggregate = publication_write_failure(true, PublicationRow::Aggregate);
        let log = publication_write_failure(true, PublicationRow::Log);
        let other_aggregate = publication_write_failure(false, PublicationRow::Aggregate);
        let other_log = publication_write_failure(false, PublicationRow::Log);
        assert(aggregate is Duplicate && log is SequenceConflict && other_aggregate is Driver && other_log is Driver); // checks publication_write_failure_rule with lifecycle_publication_client::a_duplicate_key_names_the_row_that_it_met in lifecycle_publication::a_duplicate_key_is_a_refusal_for_its_row
    }
}

use cma_core_store::agent_log_segments::writer_projection::limits::{
    bytes_allowed, evidence_rows_allowed,
};
use vstd::prelude::*;

verus! {
    fn publication_bson_must_encode_and_fit_the_inclusive_limit() {
        let exact = bytes_allowed(Some(262_144));
        let too_large = bytes_allowed(Some(262_145));
        let failed = bytes_allowed(None);
        assert(exact && !too_large && !failed); // checks writer_projection_bytes_rule with publication_bson_must_encode_and_fit_the_inclusive_limit in writer_projection_limits::publication_bson_must_encode_and_fit_the_inclusive_limit
    }

    fn publication_evidence_counts_distinct_upserts() {
        let empty = evidence_rows_allowed(0);
        let full = evidence_rows_allowed(320);
        let too_many = evidence_rows_allowed(321);
        assert(empty && full && !too_many); // checks writer_projection_evidence_rows_rule with publication_evidence_counts_distinct_upserts in writer_projection_limits::publication_evidence_counts_distinct_upserts
    }
}

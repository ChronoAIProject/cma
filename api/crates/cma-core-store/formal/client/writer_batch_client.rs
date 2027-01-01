use cma_core_store::agent_log_segments::writer_plan::{
    batch::{
        append, batch_codec_answers_once, stamp, writer_batch_step_rule, Assembly, AssemblyError, SourceRow,
    },
    preflight::PublicationBinding,
};
use vstd::prelude::*;

verus! {
    fn batch_stamp_uses_the_observed_rows_bytes_and_head() {
        let head = PublicationBinding { agent: "agt_one", incarnation: "retained", last_seq: 71 };
        let full = stamp(head, 64, 16384);
        let empty = stamp(head, 0, 0);
        let extra = stamp(head, 65, 16385);
        assert((full matches Some(s) && s.row_count == 64 && s.encoded_bytes == 16384 && s.binding.agent@ == "agt_one"@ && s.binding.incarnation@ == "retained"@ && s.binding.last_seq == 71) && (empty matches Some(s) && s.row_count == 0 && s.encoded_bytes == 0) && extra is None); // checks writer_batch_stamp_rule with batch_stamp_uses_the_observed_rows_bytes_and_head in writer_batch::batch_stamp_uses_the_observed_rows_bytes_and_head
    }

    fn assembly_appends_only_the_constructed_row_from_the_measured_bytes() {
        let head = PublicationBinding { agent: "agt_assembly", incarnation: "retained", last_seq: 5 };
        let source = SourceRow { agent: head.agent, sequence: 7, created: false };
        let mut batch = Assembly { rows: vec![5u8], encoded_bytes: 9 };
        let result = append(
            &mut batch, head, source,
            || -> (encoded: Result<Vec<u8>, u8>)
                ensures encoded matches Ok(bytes) && bytes@ == seq![9u8, 1u8],
            { Ok(vec![9u8, 1u8]) },
            |bytes: Vec<u8>| -> (raw: Result<u8, u8>)
                ensures raw == if bytes@.len() == 2 && bytes@[0] == 9 && bytes@[1] == 1 {
                    Ok(77u8)
                } else { Err(13u8) },
            {
                if bytes.len() == 2 && bytes[0] == 9 && bytes[1] == 1 { Ok(77) } else { Err(13) }
            },
        );
        assert(result == Ok(()) && batch.rows@ == seq![5u8, 77u8] && batch.encoded_bytes == 11); // checks writer_batch_step_rule with assembly_appends_only_the_constructed_row_from_the_measured_bytes in writer_batch::assembly_appends_only_the_constructed_row_from_the_measured_bytes
    }

    fn assembly_refuses_wrong_custody_before_any_codec_outcome() {
        let head = PublicationBinding { agent: "agt_assembly", incarnation: "retained", last_seq: 5 };
        let source = SourceRow { agent: "agt_other", sequence: 7, created: false };
        let mut batch = Assembly { rows: vec![5u8], encoded_bytes: 9 };
        let result = append(
            &mut batch, head, source,
            || -> (encoded: Result<Vec<u8>, u8>) ensures encoded == Err(19u8) { Err(19) },
            |_bytes: Vec<u8>| -> (raw: Result<u8, u8>) ensures raw == Err(20u8) { Err(20) },
        );
        assert(result == Err(AssemblyError::RowIdentity) && batch.rows@ == seq![5u8] && batch.encoded_bytes == 9);
    }

    /// The same row added to the same batch has one result, and one batch after it.
    proof fn a_batch_step_has_one_answer<
        Row, Error, Encode: FnOnce() -> Result<Vec<u8>, Error>, Construct: FnOnce(Vec<u8>) -> Result<Row, Error>,
    >(
        head: PublicationBinding<'_>, source: SourceRow<'_>, before: Seq<Row>, prior: i64, encode: Encode, construct: Construct,
        after: Seq<Row>, total: i64, result: Result<(), AssemblyError<Error>>,
        other_after: Seq<Row>, other_total: i64, other: Result<(), AssemblyError<Error>>,
    )
        requires
            batch_codec_answers_once(head, source, before.len(), prior, encode, construct),
            writer_batch_step_rule(head, source, before, prior, encode, construct, after, total, result),
            writer_batch_step_rule(head, source, before, prior, encode, construct, other_after, other_total, other),
        ensures
            result == other,
            after == other_after,
            total == other_total,
    {
    }
}

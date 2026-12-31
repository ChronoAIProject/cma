verus! {
    pub open spec fn writer_batch_stamp_rule(
        head: PublicationBinding<'_>,
        rows: usize,
        encoded_bytes: i64,
        result: Option<BatchStamp<'_>>,
    ) -> bool {
        match result {
            None => rows > 64,
            Some(stamp) => {
                &&& rows <= 64
                &&& stamp.binding.agent@ == head.agent@
                &&& stamp.binding.incarnation@ == head.incarnation@
                &&& stamp.binding.last_seq == head.last_seq
                &&& stamp.row_count as int == rows as int
                &&& stamp.encoded_bytes == encoded_bytes
            }
        }
    }

    #[verifier::prophetic]
    pub open spec fn writer_batch_step_rule<
        Row, Error, Encode: FnOnce() -> Result<Vec<u8>, Error>,
        Construct: FnOnce(Vec<u8>) -> Result<Row, Error>,
    >(
        head: PublicationBinding<'_>, source: SourceRow<'_>, before: Seq<Row>, prior: i64,
        encode: Encode, construct: Construct, after: Seq<Row>, total: i64,
        result: Result<(), AssemblyError<Error>>,
    ) -> bool {
        let addressed = head.last_seq as int + before.len() + 1;
        let matches = before.len() < 64 && 0 <= addressed <= 9_007_199_254_740_991
            && head.agent@ == source.agent@ && source.sequence as int == addressed
            && source.created == (addressed == 1);
        let unchanged = after == before && total == prior;
        if !matches {
            result == Err(AssemblyError::RowIdentity) && unchanged
        } else {
            exists|encoded: Result<Vec<u8>, Error>| #[trigger] encode.ensures((), encoded)
                && match encoded {
                    Err(error) => result == Err(AssemblyError::Encode(error)) && unchanged,
                    Ok(bytes) => {
                        let next = prior as int + bytes@.len();
                        if bytes@.len() > 16_777_216 || next > 69_206_016 {
                            result == Err(AssemblyError::Capacity) && unchanged
                        } else {
                            exists|raw: Result<Row, Error>| #[trigger] construct.ensures((bytes,), raw)
                                && match raw {
                                    Err(error) => result == Err(AssemblyError::Encode(error)) && unchanged,
                                    Ok(row) => result == Ok(()) && after == before.push(row) && total as int == next,
                                }
                        }
                    }
                }
        }
    }
}

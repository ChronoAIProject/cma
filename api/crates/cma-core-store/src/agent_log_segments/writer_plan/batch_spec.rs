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

    // The next row of the batch stands at the position after the head and the rows before it.
    pub open spec fn batch_row_is_next(head: PublicationBinding<'_>, source: SourceRow<'_>, rows: nat) -> bool {
        let addressed = head.last_seq as int + rows + 1;
        rows < 64 && 0 <= addressed <= 9_007_199_254_740_991
            && head.agent@ == source.agent@ && source.sequence as int == addressed
            && source.created == (addressed == 1)
    }

    // Only the next row is encoded, to one content or one error. Only content that fits is made into a row, and equal
    // content then has one result.
    #[verifier::prophetic]
    pub open spec fn batch_codec_answers_once<
        Row, Error, Encode: FnOnce() -> Result<Vec<u8>, Error>,
        Construct: FnOnce(Vec<u8>) -> Result<Row, Error>,
    >(
        head: PublicationBinding<'_>, source: SourceRow<'_>, rows: nat, prior: i64, encode: Encode, construct: Construct,
    ) -> bool {
        batch_row_is_next(head, source, rows) ==> {
            &&& forall|one: Result<Vec<u8>, Error>, other: Result<Vec<u8>, Error>|
                #[trigger] encode.ensures((), one) && #[trigger] encode.ensures((), other) ==> match (one, other) {
                    (Ok(bytes), Ok(also)) => bytes@ =~= also@,
                    (Err(error), Err(also)) => error == also,
                    _ => false,
                }
            &&& forall|bytes: Vec<u8>, also: Vec<u8>, one: Result<Row, Error>, other: Result<Row, Error>|
                #[trigger] construct.ensures((bytes,), one) && #[trigger] construct.ensures((also,), other)
                    && encode.ensures((), Ok(bytes)) && encode.ensures((), Ok(also))
                    && bytes@.len() <= 16_777_216 && prior as int + bytes@.len() <= 69_206_016
                    ==> one == other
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

verus! {

/// The decoder gives one result for each row, including its item or its error.
#[verifier::prophetic]
pub open spec fn single_result<D, A, E, F: Fn(&D) -> Result<A, E>>(decode: F) -> bool {
    forall|row: &D, one: Result<A, E>, other: Result<A, E>|
        #[trigger] decode.ensures((row,), one) && #[trigger] decode.ensures((row,), other) ==> one == other
}

#[verifier::prophetic]
pub open spec fn row_is_read<D, A, E, F: Fn(&D) -> Result<A, E>>(row: D, decode: F) -> bool {
    exists|item: A| #[trigger] decode.ensures((&row,), Ok(item))
}

#[verifier::prophetic]
pub open spec fn decoded_rows_rule<D, A, E, F: Fn(&D) -> Result<A, E>>(
    rows: Seq<D>, decode: F, decoded: Result<Vec<A>, E>,
) -> bool {
    match decoded {
        Ok(items) => items@.len() == rows.len()
            && forall|i: int| #![trigger rows[i]] #![trigger items@[i]] 0 <= i < rows.len() ==> decode.ensures((&rows[i],), Ok(items@[i])),
        Err(error) => exists|failed: int| 0 <= failed < rows.len()
            && decode.ensures((&(#[trigger] rows[failed]),), Err(error))
            && forall|i: int| 0 <= i < failed ==> row_is_read(#[trigger] rows[i], decode),
    }
}

}

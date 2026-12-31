use cma_core_store::lifecycle_execution::agent_rules::{decoded_rows, single_result};
use vstd::prelude::*;

verus! {
    pub fn a_list_holds_every_row_or_none<F: Fn(&i64) -> Result<u64, u8> + Copy>(decode: F, first: i64, second: i64, broken: i64, later: i64, one: Ghost<u64>, two: Ghost<u64>, reason: Ghost<u8>)
        requires forall|row: &i64| decode.requires((row,)), single_result(decode),
            decode.ensures((&first,), Ok(one@)), decode.ensures((&second,), Ok(two@)), decode.ensures((&broken,), Err(reason@)),
    {
        let complete: [i64; 2] = [first, second];
        let refused: [i64; 3] = [first, broken, later];
        let all = decoded_rows(&complete, decode);
        let none = decoded_rows(&refused, decode);
        assert(complete@[0] == first && complete@[1] == second && refused@[0] == first && refused@[1] == broken && refused@[2] == later);
        assert((all matches Ok(items) && items@.len() == 2 && items@[0] == one@ && items@[1] == two@) && none == Err::<Vec<u64>, u8>(reason@)); // checks decoded_rows_rule with lifecycle_agent_list_client::a_list_holds_every_row_or_none in unanswered_reads::a_list_holds_every_row_or_none
    }
}

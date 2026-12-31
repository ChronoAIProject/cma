use cma_core_store::lifecycle_execution::agent_rules::decoded_rows;
use vstd::prelude::*;

verus! {
    pub fn a_list_holds_every_row_or_none() {
        let decode = |row: &i64| -> (item: Result<u64, u8>)
            ensures item == if *row >= 0 { Ok::<u64, u8>((*row) as u64) } else if *row == -1 { Err::<u64, u8>(1) } else { Err::<u64, u8>(2) },
        { if *row >= 0 { Ok(*row as u64) } else if *row == -1 { Err(1) } else { Err(2) } };
        let complete: [i64; 2] = [4, 7];
        let broken: [i64; 3] = [4, -1, -2];
        let all = decoded_rows(&complete, decode);
        let none = decoded_rows(&broken, decode);
        assert(complete@[0] == 4 && complete@[1] == 7 && broken@[0] == 4 && broken@[1] == -1 && broken@[2] == -2);
        assert((all matches Ok(items) && items@.len() == 2 && items@[0] == 4 && items@[1] == 7) && none == Err::<Vec<u64>, u8>(1)); // checks decoded_rows_rule with lifecycle_agent_list_client::a_list_holds_every_row_or_none in unanswered_reads::a_list_holds_every_row_or_none
    }
}

use cma_core_store::workspace_worker_store::scoped_evidence::id_list::decoded_ids;
use vstd::prelude::*;

verus! {
    pub fn one_unreadable_entry_refuses_the_list(first: u64, second: u64) {
        let whole: [Option<u64>; 2] = [Some(first), Some(second)];
        let broken: [Option<u64>; 2] = [Some(first), None];
        let none: [Option<u64>; 0] = [];
        let all = decoded_ids(Some(whole.as_slice()));
        let part = decoded_ids(Some(broken.as_slice()));
        let empty = decoded_ids(Some(none.as_slice()));
        let missing = decoded_ids(None::<&[Option<u64>]>);
        assert(whole@[0] == Some(first) && whole@[1] == Some(second) && broken@[1] is None);
        let ghost exact = all is Some && all->0@.len() == 2 && all->0@[0] == first && all->0@[1] == second
            && part is None && empty is Some && empty->0@.len() == 0 && missing is None;
        assert(exact); // checks decoded_ids_rule with id_list_client::one_unreadable_entry_refuses_the_list in workspace_scoped_evidence::victim_document_requires_exact_decodable_arrays
    }
}

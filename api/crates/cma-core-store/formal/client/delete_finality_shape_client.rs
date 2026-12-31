use cma_core_store::delete_publication::finality_shape::{delete_finality_shape, FinalityShape};
use vstd::prelude::*;

verus! {
    fn only_exact_finality_shape_is_recognized(kind: Option<&str>, fields: usize, fence: Option<i64>) {
        let shape = delete_finality_shape(kind, fields, fence);
        let undispatched = delete_finality_shape(Some("undispatched"), 1, None);
        let offline = delete_finality_shape(Some("offline"), 2, Some(1));
        let zero = delete_finality_shape(Some("offline"), 2, Some(0));
        let extra = delete_finality_shape(Some("undispatched"), 2, None);
        let provider = delete_finality_shape(None, 0, None);
        assert((shape == FinalityShape::Offline ==> fields == 2 && fence.is_some()) && undispatched == FinalityShape::Undispatched && offline == FinalityShape::Offline && zero == FinalityShape::Refused && extra == FinalityShape::Refused && provider == FinalityShape::Provider); // checks delete_finality_shape_rule with delete_finality_shape_client::only_exact_finality_shape_is_recognized in delete_finality_shape::standalone_delete_finality_preserves_closed_routes
    }
}

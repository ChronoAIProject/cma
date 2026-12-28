pub use checks::{accepts_candidate, candidate_placement_result};

verus! {

pub open spec fn cursor_placement_result(scope: u64, cursor: u64, accepted: bool) -> bool {
    accepted == (scope == cursor)
}

}

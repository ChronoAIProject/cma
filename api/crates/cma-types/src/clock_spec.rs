// The private arithmetic is callable by verification clients.
pub mod checked {
    pub use super::calendar::*;
}

use vstd::string::StringSliceAdditionalSpecFns;

verus! {
pub open spec fn utc_text_result(stamp: &str, result: Option<u64>) -> bool {
    calendar::timestamp(stamp.spec_bytes(), result)
}
}

// The private arithmetic is callable by verification clients.
pub mod checked {
    pub use super::calendar::*;
}

verus! {

pub open spec fn utc_text_result(stamp: Seq<char>, result: Option<u64>) -> bool {
    calendar::timestamp(vstd::utf8::encode_utf8(stamp), result)
}

}

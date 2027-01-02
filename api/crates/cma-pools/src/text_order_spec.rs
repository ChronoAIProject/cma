use vstd::string::StringSliceAdditionalSpecFns;
verus! {

pub open spec fn same_beginning(left: Seq<u8>, right: Seq<u8>, end: int) -> bool {
    forall |i: int| 0 <= i < end ==> #[trigger] left[i] == right[i]
}

pub open spec fn first_difference(left: Seq<u8>, right: Seq<u8>, i: int) -> bool {
    &&& 0 <= i < left.len() && i < right.len()
    &&& same_beginning(left, right, i)
    &&& left[i] != right[i]
}

pub open spec fn text_before(left: Seq<u8>, right: Seq<u8>) -> bool {
    ||| left.len() < right.len() && same_beginning(left, right, left.len() as int)
    ||| exists |i: int| #[trigger] first_difference(left, right, i) && left[i] < right[i]
}

pub open spec fn text_after_rule(text: &str, other: &str, result: bool) -> bool {
    result == text_before(other.spec_bytes(), text.spec_bytes())
}

}

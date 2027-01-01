verus! {

#[verifier::prophetic]
pub open spec fn permission_option_length_answer<'a, T, F: Fn(&'a T) -> usize>(option: &'a T, byte_length: F) -> bool {
    &&& byte_length.requires((option,))
    &&& forall |first: usize, second: usize|
        #[trigger] byte_length.ensures((option,), first) && #[trigger] byte_length.ensures((option,), second)
            ==> first == second
}

#[verifier::prophetic]
pub open spec fn permission_option_bytes_fit<'a, T, F: Fn(&'a T) -> usize>(option: &'a T, byte_length: F) -> bool {
    exists |size: usize| #[trigger] byte_length.ensures((option,), size) && size <= MAX_OPTION_BYTES
}

#[verifier::prophetic]
pub open spec fn permission_option_length_answers<'a, T, F: Fn(&'a T) -> usize>(options: &'a [T], byte_length: F) -> bool {
    options@.len() <= MAX_OPTIONS ==> forall |i: int| 0 <= i < options@.len()
        && (forall |past: int| 0 <= past < i ==> #[trigger] permission_option_bytes_fit(&options@[past], byte_length))
        ==> #[trigger] permission_option_length_answer(&options@[i], byte_length)
}

#[verifier::prophetic]
pub open spec fn permission_option_lengths_rule<'a, T, F: Fn(&'a T) -> usize>(
    options: &'a [T], byte_length: F, allowed: bool,
) -> bool {
    allowed == (options@.len() <= MAX_OPTIONS && forall |i: int| 0 <= i < options@.len()
        ==> #[trigger] permission_option_bytes_fit(&options@[i], byte_length))
}

}

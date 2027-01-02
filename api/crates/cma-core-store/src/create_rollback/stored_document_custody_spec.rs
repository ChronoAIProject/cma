verus! {

#[verifier::prophetic]
pub open spec fn stored_document_match_answers<'a, D, Same: FnOnce(&'a D, &'a D) -> bool>(
    expected: &'a D, retained: Option<&'a D>, same: Same,
) -> bool {
    (retained matches Some(actual)) ==> {
        &&& same.requires((expected, actual))
        &&& exists |answer: bool| #[trigger] same.ensures((expected, actual), answer)
        &&& forall |first: bool, second: bool|
            #[trigger] same.ensures((expected, actual), first)
                && #[trigger] same.ensures((expected, actual), second) ==> first == second
    }
}

#[verifier::prophetic]
pub open spec fn stored_document_match_result<'a, D, Same: FnOnce(&'a D, &'a D) -> bool>(
    expected: &'a D, retained: Option<&'a D>, same: Same, matched: bool,
) -> bool {
    matched <==> (retained matches Some(actual) && same.ensures((expected, actual), true))
}

}

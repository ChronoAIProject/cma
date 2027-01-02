verus! {

#[verifier::prophetic]
pub open spec fn one_provider_answer<Input, Output, Read: FnOnce(Input) -> Output>(
    read: Read,
    input: Input,
) -> bool {
    &&& read.requires((input,))
    &&& (exists|answer: Output| #[trigger] read.ensures((input,), answer))
    &&& (forall|left: Output, right: Output| #[trigger] read.ensures((input,), left)
        && #[trigger] read.ensures((input,), right) ==> left == right)
}

#[verifier::prophetic]
pub open spec fn decoded_forward_provider_permit_result<Document, Permit, DocumentError, Error, Decode>(
    document: Result<Document, DocumentError>,
    missing: &Error,
    decode: Decode,
    result: &Result<Permit, Error>,
) -> bool
where
    Decode: FnOnce(Document) -> Result<Permit, Error>,
{
    match document {
        Err(_) => *result == Err(*missing),
        Ok(document) => decode.ensures((document,), *result),
    }
}

}

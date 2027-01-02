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

#[verifier::prophetic]
pub open spec fn settled_rollback_questions<Source, Home, Dispatch, Permit, D, P, Error, Read, DecodeD, DecodeP, Compare>(
    evidence: LossRollbackEvidence<Source, Home, Dispatch, Permit>, unlaunched: Read,
    decode_dispatch: DecodeD, decode_permit: DecodeP, compare: Compare,
) -> bool
where
    Read: FnOnce((Source, Home)) -> Result<bool, Error>,
    DecodeD: FnOnce(Dispatch) -> Result<D, Error>,
    DecodeP: FnOnce(Permit) -> Result<P, Error>,
    Compare: FnOnce((Source, Home, D, P)) -> bool,
{
    &&& (evidence matches LossRollbackEvidence::Unlaunched { source, home }
        ==> one_provider_answer(unlaunched, (source, home)))
    &&& (evidence matches LossRollbackEvidence::Dispatched { source, home, dispatch, permit } ==> {
        &&& one_provider_answer(decode_dispatch, dispatch)
        &&& (forall|decoded: D| #[trigger] decode_dispatch.ensures((dispatch,), Ok(decoded)) ==> {
            &&& one_provider_answer(decode_permit, permit)
            &&& (forall|decoded_permit: P| #[trigger] decode_permit.ensures((permit,), Ok(decoded_permit))
                ==> one_provider_answer(compare, (source, home, decoded, decoded_permit)))
        })
    })
}

#[verifier::prophetic]
pub open spec fn settled_rollback_result<Source, Home, Dispatch, Permit, D, P, Error, Read, DecodeD, DecodeP, Compare>(
    evidence: LossRollbackEvidence<Source, Home, Dispatch, Permit>, unlaunched: Read,
    decode_dispatch: DecodeD, decode_permit: DecodeP, compare: Compare, result: &Result<bool, Error>,
) -> bool
where
    Read: FnOnce((Source, Home)) -> Result<bool, Error>,
    DecodeD: FnOnce(Dispatch) -> Result<D, Error>,
    DecodeP: FnOnce(Permit) -> Result<P, Error>,
    Compare: FnOnce((Source, Home, D, P)) -> bool,
{
    match evidence {
        LossRollbackEvidence::Incomplete => result matches Ok(accepted) && !*accepted,
        LossRollbackEvidence::Unlaunched { source, home } =>
            unlaunched.ensures(((source, home),), *result),
        LossRollbackEvidence::Dispatched { source, home, dispatch, permit } =>
            exists|observed_dispatch: Result<D, Error>|
                #[trigger] decode_dispatch.ensures((dispatch,), observed_dispatch) && match observed_dispatch {
                    Err(error) => *result == Err(error),
                    Ok(dispatch) => exists|observed_permit: Result<P, Error>|
                        #[trigger] decode_permit.ensures((permit,), observed_permit) && match observed_permit {
                            Err(error) => *result == Err(error),
                            Ok(permit) => result matches Ok(accepted)
                                && compare.ensures(((source, home, dispatch, permit),), *accepted),
                        },
                },
    }
}

}

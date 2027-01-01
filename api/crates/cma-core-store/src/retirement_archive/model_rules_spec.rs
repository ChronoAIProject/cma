verus! {

#[verifier::prophetic]
pub open spec fn archive_root_digest_rule<T, D, F: FnOnce(T) -> D>(
    serialized: Option<T>,
    digest: F,
    result: Option<D>,
) -> bool {
    match serialized {
        None => result is None,
        Some(bytes) => result matches Some(fingerprint) && digest.ensures((bytes,), fingerprint),
    }
}

#[verifier::prophetic]
pub open spec fn digest_encoded_roots_one_answer<T, D, F: FnOnce(T) -> D>(
    serialized: Option<T>, digest: F,
) -> bool {
    match serialized {
        Some(bytes) => {
            &&& digest.requires((bytes,))
            &&& exists |answer: D| #[trigger] digest.ensures((bytes,), answer)
            &&& forall |one: D, other: D|
                #[trigger] digest.ensures((bytes,), one) && #[trigger] digest.ensures((bytes,), other)
                    ==> one == other
        },
        _ => true,
    }
}
}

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

}

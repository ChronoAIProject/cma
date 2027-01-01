verus! {

pub open spec fn approval_observes_provider<Time>(
    source: CredentialSource<Time>,
    result: bool,
) -> bool {
    result == (source is Independent)
}

}

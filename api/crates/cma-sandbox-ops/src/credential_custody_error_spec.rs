verus! {

pub open spec fn credential_custody_error_result(
    error: CredentialCustodyError,
    result: CustodyRefusal,
) -> bool {
    match error {
        CredentialCustodyError::Unavailable(detail) =>
            result matches CustodyRefusal::Unavailable(observed) && observed@ == detail@,
        CredentialCustodyError::Duplicate =>
            result matches CustodyRefusal::Unavailable(detail) && detail@ == "credential generation conflict"@,
        CredentialCustodyError::Corrupt(detail) =>
            result matches CustodyRefusal::Security(observed) && observed@ == detail@,
    }
}

pub open spec fn image_credential_custody_error_result(
    error: &CredentialCustodyError,
    result: ImageCustodyRefusal,
) -> bool {
    if error is Unavailable {
        result matches ImageCustodyRefusal::RetryAfterSeconds(delay) && delay == 1
    } else {
        result is Fatal
    }
}

}

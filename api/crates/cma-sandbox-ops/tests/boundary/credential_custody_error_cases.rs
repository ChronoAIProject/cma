use cma_sandbox_ops::credential_custody_error::{
    credential_custody_error, image_credential_custody_error, CredentialCustodyError,
    CustodyRefusal, ImageCustodyRefusal,
};

#[test]
fn custody_error_preserves_the_existing_class_and_detail() {
    let unavailable = CredentialCustodyError::Unavailable("temporary detail".into());
    assert_eq!(
        unavailable.to_string(),
        "credential custody unavailable: temporary detail"
    );
    assert_eq!(
        credential_custody_error(unavailable),
        CustodyRefusal::Unavailable("temporary detail".into())
    );

    let duplicate = CredentialCustodyError::Duplicate;
    assert_eq!(
        duplicate.to_string(),
        "credential generation already exists"
    );
    assert_eq!(
        credential_custody_error(duplicate),
        CustodyRefusal::Unavailable("credential generation conflict".into())
    );

    let corrupt = CredentialCustodyError::Corrupt("corrupt detail".into());
    assert_eq!(
        corrupt.to_string(),
        "stored credential custody is not usable: corrupt detail"
    );
    assert_eq!(
        credential_custody_error(corrupt),
        CustodyRefusal::Security("corrupt detail".into())
    );
}

#[test]
fn image_custody_error_retries_only_unavailability() {
    for (error, expected) in [
        (
            CredentialCustodyError::Unavailable("temporarily unavailable".into()),
            ImageCustodyRefusal::RetryAfterSeconds(1),
        ),
        (
            CredentialCustodyError::Corrupt("corrupt".into()),
            ImageCustodyRefusal::Fatal,
        ),
        (
            CredentialCustodyError::Duplicate,
            ImageCustodyRefusal::Fatal,
        ),
    ] {
        assert_eq!(image_credential_custody_error(&error), expected);
    }
}

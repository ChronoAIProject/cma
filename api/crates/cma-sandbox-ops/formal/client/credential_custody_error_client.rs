use cma_sandbox_ops::credential_custody_error::{
    credential_custody_error, image_credential_custody_error, CredentialCustodyError,
    CustodyRefusal, ImageCustodyRefusal,
};
use vstd::prelude::*;

verus! {

pub fn check_custody_error(temporary_detail: String, corrupt_detail: String) {
    let ghost temporary_text = temporary_detail@;
    let ghost corrupt_text = corrupt_detail@;
    let temporary = credential_custody_error(CredentialCustodyError::Unavailable(temporary_detail));
    let corrupt = credential_custody_error(CredentialCustodyError::Corrupt(corrupt_detail));
    let duplicate = credential_custody_error(CredentialCustodyError::Duplicate);
    assert((temporary matches CustodyRefusal::Unavailable(detail) && detail@ == temporary_text) && (corrupt matches CustodyRefusal::Security(detail) && detail@ == corrupt_text) && (duplicate matches CustodyRefusal::Unavailable(detail) && detail@ == "credential generation conflict"@)); // checks credential_custody_error_result with credential_custody_error_client::check_custody_error in credential_custody_error_cases::custody_error_preserves_the_existing_class_and_detail
}

pub fn check_image_custody_error(temporary_detail: String, corrupt_detail: String) {
    let temporary = image_credential_custody_error(&CredentialCustodyError::Unavailable(temporary_detail));
    let corrupt = image_credential_custody_error(&CredentialCustodyError::Corrupt(corrupt_detail));
    let duplicate = image_credential_custody_error(&CredentialCustodyError::Duplicate);
    assert((temporary matches ImageCustodyRefusal::RetryAfterSeconds(delay) && delay == 1) && corrupt is Fatal && duplicate is Fatal); // checks image_credential_custody_error_result with credential_custody_error_client::check_image_custody_error in credential_custody_error_cases::image_custody_error_retries_only_unavailability
}

}

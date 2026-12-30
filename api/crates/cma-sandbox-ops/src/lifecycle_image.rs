//! Immutable machine image checks shared by admission, configuration and triggers.

use crate::{lifecycle_admission_rules::immutable_image_name, rules::history_digest_valid};

// formal: blocked — Split the precise immutable image separator using the standard string library, then apply proved repository name and digest qualification | lifecycle_admission::immutable_image_reference
pub fn valid_immutable_image(value: &str) -> bool {
    let Some((name, digest)) = value.rsplit_once("@sha256:") else {
        return false;
    };
    immutable_image_name(name.as_bytes()) && history_digest_valid(digest.as_bytes())
}

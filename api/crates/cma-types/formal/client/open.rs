// Concrete example for the statement that still lacks a proof.
use crate::{ActivityDetail, DetailKey};

pub fn empty_detail() -> bool {
    ActivityDetail::new().get(DetailKey::Model).is_none()
}

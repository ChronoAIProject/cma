use std::{error::Error, io, ptr};

use cma_sandbox_contract::ingress_budget::{
    admitted_error::{AdmittedError, AdmittedErrorOwner},
    failure::AdmissionRefusal,
};

#[derive(Debug)]
struct OwnedError {
    payload: io::Error,
    policy: u32,
    bytes: usize,
}

impl AdmittedErrorOwner for OwnedError {
    type Error = io::Error;
    type Policy = u32;

    fn error(&self) -> &Self::Error {
        &self.payload
    }

    fn belongs_to(&self, policy: &Self::Policy) -> bool {
        self.policy == *policy
    }

    fn requested_bytes(&self) -> usize {
        self.bytes
    }
}

#[test]
fn admitted_error_preserves_the_actual_owner_and_static_variants() {
    let refusal = AdmissionRefusal::AtCapacity { phase: "ingress" };
    let refused = AdmittedError::<OwnedError>::from(refusal);
    assert_eq!(refused.refusal(), Some(refusal));
    assert_eq!(
        refused.to_string(),
        "ingress allocation capacity exhausted during ingress",
    );
    assert_eq!(
        AdmissionRefusal::InvalidPlan { phase: "layout" }.to_string(),
        "ingress allocation plan exceeds its supported bounds during layout",
    );
    assert!(refused.as_adapter().is_none());
    assert!(refused.source().is_none());

    let unavailable = AdmittedError::<OwnedError>::Unavailable("waiting");
    assert_eq!(unavailable.to_string(), "runtime unavailable: waiting");
    assert_eq!(unavailable.requested_bytes(), 0);
    assert!(unavailable.belongs_to(&17));
    let unsupported = AdmittedError::<OwnedError>::Unsupported("hint");
    assert_eq!(
        unsupported.to_string(),
        "runtime capability is not supported: hint",
    );

    let owned = AdmittedError::Adapter(OwnedError {
        payload: io::Error::other("original error"),
        policy: 7,
        bytes: 4096,
    });
    assert_eq!(owned.refusal(), None);
    assert_eq!(owned.requested_bytes(), 4096);
    assert!(owned.belongs_to(&7));
    assert!(!owned.belongs_to(&8));
    assert_eq!(owned.to_string(), "original error");
    assert!(ptr::eq(
        owned.as_adapter().unwrap(),
        owned.source().unwrap().downcast_ref::<io::Error>().unwrap(),
    ));
}

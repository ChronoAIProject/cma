//! Count complete attachment lifetimes, including independently retained owners.

use super::admission_rules::{attachment_admission, next_attachment_slot, AttachmentAdmission};
use super::{
    custody::SharedCustody, AdmissionRefusal, AllocationPlan, IngressBudget, IngressClass,
    IngressOwnershipPolicy, ReservationBundle,
};
use std::sync::atomic::Ordering;

/// One startup admission. Cloning its derived policy retains this attachment;
/// opening another attachment requires another token from the process policy.
/// This governs allocation overlap only and conveys no effect authority.
pub struct IngressAttachment {
    policy: IngressOwnershipPolicy,
}

pub(super) struct AttachmentStorage {
    _storage: ReservationBundle,
    _slot: Slot,
}

struct Slot(IngressBudget);

impl IngressOwnershipPolicy {
    /// Admit before constructing the socket or starting its codec/source work.
    /// Use this token's policy for every derived allocation and consume the token
    /// exactly once at conversation open. Derived owners retain the slot even
    /// after the connection closes; sharing a root alone does not retain it.
    // formal: core — Select the original refusal before touching the process slot or capacity. | ingress_budget::admission_rules::attachment_admission
    pub fn admit_attachment(&self) -> Result<IngressAttachment, AdmissionRefusal> {
        let maximum = self.bounds.maximum_attachments();
        let maximum = match attachment_admission(maximum, maximum.is_some() && self.root.3.is_some()) {
            AttachmentAdmission::Unconfigured => {
                return Err(AdmissionRefusal::InvalidPlan {
                    phase: "attachment limit is not configured",
                });
            }
            AttachmentAdmission::Attached => {
                return Err(AdmissionRefusal::InvalidPlan {
                    phase: "attachment admission requires the process policy",
                });
            }
            AttachmentAdmission::Acquire(maximum) => maximum,
        };
        let slot = Slot::acquire(self.root.clone(), maximum)?;
        let storage = self.admit(
            IngressClass::Data,
            AllocationPlan::checked(
                "attachment lifetime owner",
                &[
                    size_of::<AttachmentStorage>(),
                    2 * size_of::<usize>(),
                    align_of::<AttachmentStorage>(),
                ],
            )?,
        )?;
        let mut policy = self.clone();
        policy.root.3 = Some(SharedCustody::new(AttachmentStorage {
            _storage: storage,
            _slot: slot,
        }));
        Ok(IngressAttachment { policy })
    }
}

impl IngressAttachment {
    pub fn policy(&self) -> &IngressOwnershipPolicy {
        &self.policy
    }

    pub fn into_policy(self) -> IngressOwnershipPolicy {
        self.policy
    }
}

impl Slot {
    // formal: core — Keep the original atomic update and use the checked successor on each observed count. | ingress_budget::admission_rules::next_attachment_slot
    fn acquire(root: IngressBudget, maximum: usize) -> Result<Self, AdmissionRefusal> {
        root.1
            .classes
            .get()
            .expect("policy installs attachment limits")
            .active_attachments
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |active| {
                next_attachment_slot(active, maximum)
            })
            .map_err(|_| AdmissionRefusal::AtCapacity {
                phase: "concurrent ingress attachments",
            })?;
        Ok(Self(root))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let previous = self
            .0
             .1
            .classes
            .get()
            .expect("attachment retains its process policy")
            .active_attachments
            .fetch_sub(1, Ordering::AcqRel);
        debug_assert!(previous > 0, "attachment slot released exactly once");
    }
}

#[cfg(test)]
#[path = "attachment_tests.rs"]
mod tests;

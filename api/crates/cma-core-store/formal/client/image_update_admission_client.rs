use cma_core_store::sandbox_transactions::image_update_admission::rules::{
    credential_epoch, image_admission_conflict, image_admission_filter_fields, AdmissionFence,
    CredentialReceiver, ImageAdmissionCheck,
};
use vstd::prelude::*;

verus! {
    pub fn keeps_or_advances_exact_epoch(observed: i64, member: &str) {
        let absent = credential_epoch(observed, None, CredentialReceiver::Absent, member);
        let malformed = credential_epoch(observed, None, CredentialReceiver::Malformed, member);
        let prior = credential_epoch(4, Some("previous"), CredentialReceiver::Absent, "next");
        let same_epoch = credential_epoch(4, None, CredentialReceiver::Grant {
            epoch: Some(4), member: Some("next"),
        }, "next");
        let older = credential_epoch(4, None, CredentialReceiver::Grant {
            epoch: Some(3), member: None,
        }, "next");
        let overflow = credential_epoch(i64::MAX, Some("previous"), CredentialReceiver::Absent, "next");
        proof { reveal_strlit("previous"); reveal_strlit("next"); }
        assert(absent == Some(observed) && malformed is None && prior == Some(5) && same_epoch == Some(4) && older == Some(4) && overflow is None); // checks image_admission_epoch_rule with image_update_admission_client::keeps_or_advances_exact_epoch in image_update_admission::receiver_epoch_requires_original_member_and_valid_grant
    }

    pub fn distinguishes_stale_fence(fence: AdmissionFence) {
        let ghost is_stale = fence is Stale;
        let decision = image_admission_conflict(fence);
        let current = image_admission_conflict(AdmissionFence::Current);
        let stale = image_admission_conflict(AdmissionFence::Stale);
        assert(decision == is_stale && !current && stale); // checks image_admission_conflict_rule with image_update_admission_client::distinguishes_stale_fence in image_update_admission::receiver_epoch_requires_original_member_and_valid_grant
    }

    pub fn keeps_original_paths() {
        let fields = image_admission_filter_fields(4, 17, 23);
        let ghost exact = fields.stored_lease@ == "op_lease"@ && fields.owner@ == "owner"@
            && fields.revision@ == "revision"@ && fields.revision_error@ == "image update revision"@
            && (fields.checks@[0] matches ImageAdmissionCheck::UnchangedLease { path }
                && path@ == "$op_lease"@)
            && (fields.checks@[1] matches ImageAdmissionCheck::UnchangedEpoch { path, default, expected }
                && path@ == "$owner_epoch"@ && default == 1 && expected == 4)
            && (fields.checks@[2] matches ImageAdmissionCheck::Before { clock, cutoff_ms }
                && clock@ == "$$NOW"@ && cutoff_ms == 17)
            && (fields.checks@[3] matches ImageAdmissionCheck::Before { clock, cutoff_ms }
                && clock@ == "$$NOW"@ && cutoff_ms == 23);
        assert(exact); // checks image_admission_filter_rule with image_update_admission_client::keeps_original_paths in image_update_admission::receiver_epoch_requires_original_member_and_valid_grant
    }
}

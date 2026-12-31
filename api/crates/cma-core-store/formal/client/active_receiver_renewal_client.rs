use cma_core_store::work_schema::active_receiver_renewal::rules::*;
use vstd::prelude::*;

verus! {
    pub fn epoch_is_positive_and_fits_the_retained_signed_field(epoch: u64) {
        let actual = receiver_epoch(epoch);
        let zero = receiver_epoch(0);
        let last = receiver_epoch(i64::MAX as u64);
        let overflow = receiver_epoch(i64::MAX as u64 + 1);
        assert((actual is OutOfRange <==> epoch > i64::MAX as u64) && zero is Unowned && last == ReceiverEpoch::Stored(i64::MAX) && overflow is OutOfRange); // checks receiver_epoch_rule as active-renewal-epoch with active_receiver_renewal_client::epoch_is_positive_and_fits_the_retained_signed_field in active_receiver_renewal::receiver_filter_preserves_exact_epoch_and_revision_witness
    }

    pub fn deadline_is_three_seconds_and_never_wraps(server_now: i64) {
        let deadline = renewal_deadline(server_now);
        let ordinary = renewal_deadline(1_000);
        let overflow = renewal_deadline(i64::MAX);
        assert((deadline matches Some(value) ==> value as int - server_now as int == 3_000) && ordinary == Some(4_000i64) && overflow is None); // checks receiver_deadline_rule as active-renewal-deadline with active_receiver_renewal_client::deadline_is_three_seconds_and_never_wraps in active_receiver_renewal::renewal_changes_only_after_the_original_write_or_readback
    }

    pub fn only_one_match_or_an_uncertain_write_can_renew() {
        let applied = receiver_write(ReceiverWrite::Matched(1));
        let none = receiver_write(ReceiverWrite::Matched(0));
        let many = receiver_write(ReceiverWrite::Matched(2));
        let write_error = receiver_write(ReceiverWrite::Failed(RenewalFailure::WriteError));
        let command = receiver_write(ReceiverWrite::Failed(RenewalFailure::CommandError));
        let no_server = receiver_write(ReceiverWrite::Failed(RenewalFailure::NoServerSelected));
        let uncertain = receiver_write(ReceiverWrite::Failed(RenewalFailure::Other));
        assert(applied is Applied && none is Lost && many is Lost && write_error is Lost && command is Lost && no_server is Lost && uncertain is ReadBack); // checks receiver_write_rule as active-renewal-write with active_receiver_renewal_client::only_one_match_or_an_uncertain_write_can_renew in active_receiver_renewal::renewal_changes_only_after_the_original_write_or_readback
    }

    pub fn readback_requires_exact_custody_and_a_new_expiry(epoch: u64, fence: u64, previous: i64, requested: i64, observed_epoch: u64, observed_fence: u64, expiry: i64) {
        let proven = renew_readback_proves_applied(epoch, fence, previous, requested, observed_epoch, observed_fence, expiry);
        let accepted = renew_readback_proves_applied(7, 9, 20, 30, 7, 9, 30);
        let stale = renew_readback_proves_applied(7, 9, 30, 30, 7, 9, 30);
        let foreign = renew_readback_proves_applied(7, 9, 20, 30, 8, 9, 35);
        assert((proven ==> observed_epoch == epoch && observed_fence == fence && expiry > previous && expiry >= requested) && accepted && !stale && !foreign); // checks receiver_readback_rule as active-renewal-readback with active_receiver_renewal_client::readback_requires_exact_custody_and_a_new_expiry in active_receiver_renewal::renewal_changes_only_after_the_original_write_or_readback
    }

    pub fn credential_delivery_requires_the_original_revision_mirrors() {
        let delivery = receiver_revision_fields(true);
        let workspace = receiver_revision_fields(false);
        assert(workspace is None && (delivery matches Some((grant, parent)) && grant@ == "$active_credential_receiver.revision"@ && parent@ == "$revision"@)); // checks receiver_revision_rule as active-renewal-revision with active_receiver_renewal_client::credential_delivery_requires_the_original_revision_mirrors in active_receiver_renewal::receiver_filter_preserves_exact_epoch_and_revision_witness
    }
}

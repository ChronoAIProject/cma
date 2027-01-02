use vstd::string::StringSliceAdditionalSpecFns;
use cma_types::resource_access::{digest_rule, has_non_whitespace};

verus! {

pub open spec fn checkpoint_history_presence_rule(latest: bool, previous: bool) -> bool {
    previous ==> latest
}

pub open spec fn checkpoint_history_epoch_rule(latest: Option<u64>, previous: u64) -> bool {
    latest matches Some(epoch) && previous < epoch
}

pub open spec fn rotation_accounting_rule(rotations: u32, timestamp: Option<Option<u64>>) -> bool {
    (rotations == 0 && timestamp is None)
        || (rotations > 0 && timestamp matches Some(Some(_)))
}

pub open spec fn retirement_archive_digests_rule(first: &str, second: &str, third: &str) -> bool {
    digest_rule(first.spec_bytes()) && digest_rule(second.spec_bytes()) && digest_rule(third.spec_bytes())
}

pub open spec fn retirement_archive_header_rule(
    format: u32, nil: bool, operation: &str, canonical: &str,
) -> bool {
    format == 1 && !nil && operation@ == canonical@
}

pub open spec fn retirement_archive_phase_rule(status: SandboxStatus, verified: bool) -> bool {
    status is Retiring || (status is Retired && verified)
}

pub open spec fn checkpoint_record_rule(
    epoch: u64, object: &str, archive: &str, manifest: &str, sealed_at: Option<u64>,
) -> bool {
    epoch > 0 && has_non_whitespace(object@)
        && digest_rule(archive.spec_bytes()) && digest_rule(manifest.spec_bytes())
        && sealed_at is Some
}

pub open spec fn checkpoint_conversation_rule(
    agent: &str, conversation: &str, archive: &str, previous_order: Option<Ordering>, new_conversation: bool,
) -> bool {
    has_non_whitespace(agent@) && has_non_whitespace(conversation@)
        && conversation.spec_bytes().len() <= 512 && digest_rule(archive.spec_bytes())
        && (previous_order is None || previous_order matches Some(Ordering::Less))
        && new_conversation
}

pub open spec fn checkpoint_manifest_rule(computed: &str, retained: &str) -> bool {
    computed@ == retained@
}

pub open spec fn checkpoint_framed_length_rule(length: u128, encoded: Option<u64>) -> bool {
    &&& (encoded is Some) == (length <= u64::MAX as u128)
    &&& encoded is Some ==> encoded->0 as u128 == length
}

}

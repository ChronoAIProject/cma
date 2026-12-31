use cma_core_store::agent_log_storage::metadata::rules::{head_digest_input, history_digest_input};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn the_head_uses_the_exact_raw_document(raw: &[u8]) {
    let (domain, bytes) = head_digest_input(raw);
    let (empty_domain, empty) = head_digest_input(&[]);
    let ghost exact = domain@ == "cma.agent-log.head.v1\0"@ && bytes@ == raw@
        && empty_domain@ == domain@ && empty@.len() == 0;
    assert(exact); // checks legacy_head_digest_input with agent_log_metadata_client::the_head_uses_the_exact_raw_document in agent_log_strand_c::legacy_log_digests_preserve_original_fields
}

pub fn the_creation_worktree_finishes_the_history() {
    let (domain, fields) = history_digest_input("agt", "key", "fingerprint", "date", "workspace", "original");
    let ghost exact = domain@ == "cma.agent-log.history.v1\0"@
        && fields@[0]@ == "agt"@ && fields@[1]@ == "key"@ && fields@[2]@ == "fingerprint"@
        && fields@[3]@ == "date"@ && fields@[4]@ == "workspace"@ && fields@[5]@ == "original"@;
    assert(exact); // checks legacy_history_digest_input with agent_log_metadata_client::the_creation_worktree_finishes_the_history in agent_log_strand_c::legacy_log_digests_preserve_original_fields
}

}

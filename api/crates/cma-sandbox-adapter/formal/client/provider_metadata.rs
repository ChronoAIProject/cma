use cma_sandbox_adapter::provider_metadata::provider_metadata_label_rewrite;
use vstd::prelude::*;

verus! {

pub fn check_provider_metadata_label(value: &[u8], decoding: bool) {
    let rewrite = provider_metadata_label_rewrite(value, decoding);
    let ghost offset = if decoding { 2int } else { 0int };
    let ghost shape = value@.len() == 43 + offset
        && (!decoding || (value@[0] == 104 && value@[1] == 46))
        && (value@[offset] == 45 || value@[offset] == 95);
    let ghost alphabet = forall |i: int| offset <= i < value@.len() ==> {
        let byte = (#[trigger] value@[i]) as int;
        48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122 || byte == 45 || byte == 95
    };
    assert(rewrite == (shape && alphabet)); // checks provider_metadata_label_rule with check_provider_metadata_label in provider_metadata_policy_rejects_malformed_label_text
}

pub fn check_provider_metadata_examples() {
    let mut raw = [b'a'; 43];
    raw[0] = b'-';
    let mut encoded = [b'b'; 45];
    encoded[0] = b'h';
    encoded[1] = b'.';
    encoded[2] = b'_';
    let bare = provider_metadata_label_rewrite(&raw, false);
    let unpack = provider_metadata_label_rewrite(&encoded, true);
    let missing = provider_metadata_label_rewrite(&raw, true);
    encoded[1] = b'!';
    let malformed = provider_metadata_label_rewrite(&encoded, true);
    assert(bare);
    assert(unpack);
    assert(!malformed);
    assert(!missing);
}

}

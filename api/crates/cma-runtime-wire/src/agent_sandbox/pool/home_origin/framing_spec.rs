use crate::byte_sink::framed_u64;
use crate::byte_sink::digest_hex_rule;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
pub open spec fn claim_name_encoding(before: Seq<u8>, after: Seq<u8>, deployment: Seq<u8>, sandbox: Seq<u8>, generation: Seq<u8>) -> bool {
    after =~= before + b"cma:v2:pool-claim:"@
        + framed_u64(deployment) + framed_u64(sandbox) + framed_u64(generation)
}

pub open spec fn claim_digest_text_rule(digest: Seq<u8>, text: Seq<char>) -> bool {
    &&& text.len() == 58
    &&& text.take(10) =~= "cma-claim-"@
    &&& digest_hex_rule(digest.take(24), text.skip(10))
}
}

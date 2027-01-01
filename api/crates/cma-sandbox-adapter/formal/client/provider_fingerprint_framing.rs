use cma_sandbox_adapter::provider_fingerprint_framing::*;
use cma_runtime_wire::byte_sink::{be_u64, framed_u64, ByteSink};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;

verus! {
pub fn check_provider_fingerprint_strings(sink: &mut impl ByteSink, values: &[String])
    requires values@.len() == 1,
{
    let ghost before = sink.written();
    encode_provider_strings(sink, values);
    reveal_with_fuel(provider_strings_prefix, 2);
    assert(sink.written() =~= before + be_u64(1) + framed_u64(encode_utf8(values@[0]@))); // checks provider_fingerprint_strings_rule with check_provider_fingerprint_strings in deployment_metadata_policy::provider_fingerprint_frame_preserves_every_ordered_field
}

pub fn check_provider_fingerprint_pairs(sink: &mut impl ByteSink, pairs: &[(&str, &str)])
    requires pairs@.len() == 1,
{
    let ghost before = sink.written();
    encode_provider_pairs(sink, pairs);
    reveal_with_fuel(provider_pairs_prefix, 2);
    let ghost expected = before + be_u64(1) + framed_u64(pairs@[0].0.spec_bytes()) + framed_u64(pairs@[0].1.spec_bytes());
    assert(sink.written() =~= expected); // checks provider_fingerprint_pairs_rule with check_provider_fingerprint_pairs in deployment_metadata_policy::provider_fingerprint_frame_preserves_every_ordered_field
}

pub fn check_provider_metadata_count(key: &str, value: &str)
    requires key@ == "cma/spec-sha256"@,
{
    let pairs = [(key, value)];
    let count = provider_metadata_frame_count(&pairs);
    assert(recursive_fingerprint(pairs@)) by {
        assert(pairs@[0].0@ == key@);
    };
    assert(count is None); // checks provider_metadata_frame_count_rule with check_provider_metadata_count in deployment_metadata_policy::provider_fingerprint_frame_preserves_every_ordered_field
}

pub fn check_provider_fingerprint_metadata(sink: &mut impl ByteSink, key: &str, value: &str)
    requires key@ == "cma/control-plane"@,
{
    let ghost before = sink.written();
    let pairs = [(key, value)];
    reveal_with_fuel(stable_metadata_count, 2);
    reveal_with_fuel(stable_metadata_prefix, 2);
    encode_provider_metadata(sink, &pairs, 0);
    assert(sink.written() =~= before + be_u64(0)); // checks provider_fingerprint_metadata_rule with check_provider_fingerprint_metadata in deployment_metadata_policy::provider_fingerprint_frame_preserves_every_ordered_field
}

pub fn check_provider_fingerprint_base(sink: &mut impl ByteSink, image: &str) {
    let ghost before = sink.written();
    let result = encode_provider_fingerprint_base(sink, image, &[], &[], &[], Some(37), &[]);
    assert(!recursive_fingerprint(Seq::empty()));
    let ghost exact = before + b"cma-provider-sandbox-request-v1\0"@ + framed_u64(image.spec_bytes())
        + be_u64(0) + be_u64(0) + be_u64(0) + seq![1u8] + be_u64(37) + be_u64(0);
    assert(result == Ok(()) && sink.written() =~= exact); // checks provider_fingerprint_base_rule with check_provider_fingerprint_base in deployment_metadata_policy::provider_fingerprint_frame_preserves_every_ordered_field
}

pub fn check_provider_fingerprint_volumes(sink: &mut impl ByteSink, encoded: &str) {
    let ghost before = sink.written();
    encode_provider_fingerprint_volumes(sink, None);
    let ghost unchanged = sink.written();
    encode_provider_fingerprint_volumes(sink, Some(encoded));
    let ghost extended = before + b"\0cma-provider-volumes-v1\0"@ + framed_u64(encoded.spec_bytes());
    assert(unchanged =~= before && sink.written() =~= extended); // checks provider_fingerprint_volumes_rule with check_provider_fingerprint_volumes in deployment_metadata_policy::provider_fingerprint_frame_preserves_every_ordered_field
}
}

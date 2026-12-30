use vstd::prelude::*;

verus! {

pub fn check_snapshot_digest_frames(
    sink: &mut impl cma_runtime_wire::byte_sink::ByteSink,
    fields: cma_sandbox_adapter::SnapshotDigestFields<'_>, epoch: u64,
) {
    use cma_runtime_wire::byte_sink::be_u64;
    use cma_sandbox_adapter::append_snapshot_digest;
    use vstd::string::StringSliceAdditionalSpecFns;
    let ghost start = sink.written();
    let ghost admitted = fields;
    append_snapshot_digest(sink, fields, epoch);
    let ghost names_and_digests = seq![admitted.capture_id, admitted.home_request_sha256, admitted.volume_id,
        admitted.receipt_request_sha256, admitted.storage_reference, admitted.storage_generation, admitted.snapshot_class];
    let ghost domain = b"cma-home-snapshot-v1\0"@;
    assert(names_and_digests[0] == admitted.capture_id && names_and_digests[6] == admitted.snapshot_class);
    let ghost evidence = |position: int| {
        let value = names_and_digests[position].spec_bytes();
        be_u64(value.len() as u64) + value
    };
    let ghost exact = start + domain + evidence(0) + evidence(1) + evidence(2) + evidence(3)
        + evidence(4) + evidence(5) + evidence(6) + be_u64(epoch);
    assert(sink.written() =~= exact); // checks snapshot_digest_bytes_rule with check_snapshot_digest_frames in snapshot_request_digest_pins_legacy_fields_and_utf8_widths
}

pub fn check_snapshot_digest_literal(sink: &mut impl cma_runtime_wire::byte_sink::ByteSink) {
    use cma_sandbox_adapter::{append_snapshot_digest, SnapshotDigestFields};
    use vstd::string::StringSliceAdditionalSpecFns;
    let ghost before = sink.written();
    append_snapshot_digest(sink, SnapshotDigestFields {
        capture_id: "a", home_request_sha256: "", volume_id: "", receipt_request_sha256: "",
        storage_reference: "", storage_generation: "", snapshot_class: "",
    }, 7);
    proof {
        reveal_strlit("a");
        reveal_strlit("");
        assert("a"@ =~= seq!['a']);
        assert(('a' as u32) == 97);
        assert((97u32 & 127u32) == 97u32) by (bit_vector);
        assert(vstd::utf8::encode_utf8(seq!['a']) =~= seq![b'a']) by (compute);
        assert("a".spec_bytes() =~= seq![b'a']);
        assert("".spec_bytes() =~= Seq::<u8>::empty());
        assert(cma_runtime_wire::byte_sink::be_u64(0) =~= seq![0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8]) by (compute);
        assert(cma_runtime_wire::byte_sink::be_u64(1) =~= seq![0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 1u8]) by (compute);
        assert(cma_runtime_wire::byte_sink::be_u64(7) =~= seq![0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 7u8]) by (compute);
    }
    let ghost domain = b"cma-home-snapshot-v1\0"@;
    let ghost sent = sink.written().skip(before.len() as int);
    assert(domain.len() == 21);
    assert(sent.take(21) =~= domain);
    assert(sent.len() == 86 && sent[28] == 1 && sent[29] == b'a' && sent[85] == 7);
    assert forall|i: int| 30 <= i < 85 implies #[trigger] sent[i] == 0u8 by {};
}

spec fn expected_snapshot_identifier(value: &str) -> bool {
    let text = value@;
    let bytes = vstd::utf8::encode_utf8(text).len();
    let control = exists|i: int| 0 <= i < text.len() && {
        let scalar = (#[trigger] text[i]) as u32;
        scalar < 32 || 127 <= scalar < 160
    };
    0 < bytes < 254 && !control
        && (text.len() > 0 ==> !text[0].is_whitespace() && !text[text.len() - 1].is_whitespace())
}

pub fn check_snapshot_capture_header(epoch: u64, capture: &str, class: &str) {
    use cma_sandbox_adapter::snapshot_capture_header_valid;
    let valid = snapshot_capture_header_valid(epoch, capture, class);
    assert(valid == (epoch != 0 && expected_snapshot_identifier(capture) && expected_snapshot_identifier(class))); // checks snapshot_capture_header_rule with check_snapshot_capture_header in snapshot_request_digest_pins_legacy_fields_and_utf8_widths
    let kept = snapshot_capture_header_valid(1, "a", "a");
    let refused_epoch = snapshot_capture_header_valid(0, "a", "a");
    let refused_class = snapshot_capture_header_valid(1, "a", "");
    proof {
        reveal_strlit("a");
        reveal_strlit("");
        assert("a"@ =~= seq!['a']);
        assert(""@ =~= Seq::<char>::empty());
        assert(('a' as u32) == 97);
        assert((97u32 & 127u32) == 97u32) by (bit_vector);
        assert(vstd::utf8::encode_utf8(seq!['a']).len() == 1) by (compute);
        assert(vstd::utf8::encode_utf8(Seq::<char>::empty()).len() == 0) by (compute);
    }
    assert(kept && !refused_epoch && !refused_class);
}

pub fn check_snapshot_receipt_fields(
    receipt: cma_sandbox_adapter::SnapshotReceiptFields<'_>, capture: &str, digest: &str,
) {
    use cma_sandbox_adapter::{snapshot_receipt_matches, SnapshotReceiptFields};
    let ghost receipt_fields = receipt;
    let valid = snapshot_receipt_matches(receipt, capture, digest);
    let ghost admitted = receipt_fields.capture_id@ == capture@ && receipt_fields.request_digest@ == digest@
        && expected_snapshot_identifier(receipt_fields.reference) && expected_snapshot_identifier(receipt_fields.generation);
    assert(valid == admitted); // checks snapshot_receipt_fields_rule with check_snapshot_receipt_fields in snapshot_receipt_requires_source_authority_and_exact_provider_fields
    let retained = snapshot_receipt_matches(SnapshotReceiptFields {
        capture_id: "a", request_digest: "a", reference: "a", generation: "a",
    }, "a", "a");
    let other_digest = snapshot_receipt_matches(SnapshotReceiptFields {
        capture_id: "a", request_digest: "b", reference: "a", generation: "a",
    }, "a", "a");
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        assert("a"@ =~= seq!['a']);
        assert(('a' as u32) == 97);
        assert((97u32 & 127u32) == 97u32) by (bit_vector);
        assert(vstd::utf8::encode_utf8(seq!['a']).len() == 1) by (compute);
    }
    assert(retained && !other_digest);
}

}

use layer2_core::sandbox::binding::{transfer_request_valid, TransferRequestEvidence};
use vstd::prelude::*;
use vstd::string::{is_ascii, is_ascii_spec_bytes, StringSliceAdditionalSpecFns};

verus! {

pub fn check_transfer_request(facts: TransferRequestEvidence) {
    let actual = transfer_request_valid(facts);
    let request = TransferRequestEvidence {
        source: "a",
        destination: "b",
        conversation: "abcdefgh",
        source_generation: 1,
        destination_generation: 2,
        agent: "a",
        manager: "b",
        operation_id: "0000000000000000000000000000000000000000000000000000000000000000",
        request_digest: "1111111111111111111111111111111111111111111111111111111111111111",
    };
    let accepted = transfer_request_valid(request);
    let same = transfer_request_valid(TransferRequestEvidence { destination: "a", ..request });
    let zero = transfer_request_valid(TransferRequestEvidence { destination_generation: 0, ..request });
    let wrong = transfer_request_valid(TransferRequestEvidence { operation_id: "bad", ..request });
    proof {
        reveal_strlit("a");
        assert(is_ascii("a"));
        is_ascii_spec_bytes("a");
        reveal_strlit("b");
        assert(is_ascii("b"));
        is_ascii_spec_bytes("b");
        reveal_strlit("abcdefgh");
        assert(is_ascii("abcdefgh"));
        is_ascii_spec_bytes("abcdefgh");
        reveal_strlit("0000000000000000000000000000000000000000000000000000000000000000");
        assert(is_ascii("0000000000000000000000000000000000000000000000000000000000000000"));
        is_ascii_spec_bytes("0000000000000000000000000000000000000000000000000000000000000000");
        reveal_strlit("1111111111111111111111111111111111111111111111111111111111111111");
        assert(is_ascii("1111111111111111111111111111111111111111111111111111111111111111"));
        is_ascii_spec_bytes("1111111111111111111111111111111111111111111111111111111111111111");
        reveal_strlit("bad");
        assert(is_ascii("bad"));
        is_ascii_spec_bytes("bad");
    }
    assert((actual ==> facts.source@ != facts.destination@ && facts.source_generation > 0
        && facts.destination_generation > 0 && facts.manager@.len() > 0 && facts.agent.spec_bytes().len() <= 128)
        && accepted && !same && !zero && !wrong); // checks transfer_request_rule with check_transfer_request in sandbox::binding::service_tests::reset::transfer_request_requires_distinct_bindings
}

}

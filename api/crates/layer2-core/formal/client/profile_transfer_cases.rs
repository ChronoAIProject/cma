use layer2_core::sandbox::binding::{
    transfer_authority_allowed, transfer_receipt_matches, transfer_request_valid, TransferBindingOwner,
    TransferReceiptEvidence, TransferRequestEvidence, TransferSource,
};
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


pub fn check_transfer_authority(source: TransferBindingOwner, destination: TransferBindingOwner) {
    let actual = transfer_authority_allowed("source", "destination", "manager", "owner", false, source, destination);
    let source_example = TransferBindingOwner {
        binding: "source", manager: "manager", owner: "owner", organization_owned: false,
    };
    let destination_example = TransferBindingOwner { binding: "destination", ..source_example };
    let accepted = transfer_authority_allowed(
        "source", "destination", "manager", "owner", false, source_example, destination_example,
    );
    let other_kind = transfer_authority_allowed(
        "source", "destination", "manager", "owner", false, source_example,
        TransferBindingOwner { organization_owned: true, ..destination_example },
    );
    let changed_owner = transfer_authority_allowed(
        "source", "destination", "manager", "owner", false,
        TransferBindingOwner { owner: "someone-else", ..source_example }, destination_example,
    );
    assert((actual ==> source.binding@ == "source"@ && destination.binding@ == "destination"@
        && source.owner@ == "owner"@ && destination.owner@ == "owner"@
        && source.manager@ == "manager"@ && destination.manager@ == "manager"@
        && !source.organization_owned && !destination.organization_owned)
        && accepted && !other_kind && !changed_owner); // checks transfer_authority_rule with check_transfer_authority in sandbox::binding::service_tests::reset::profile_transfer_requires_exact_authority_and_retired_receipt
}

pub fn check_transfer_receipt(receipt: TransferReceiptEvidence, source: TransferSource) {
    let actual = transfer_receipt_matches(receipt, source);
    let exact_source = TransferSource {
        owner: "owner", binding: "source", generation: 1, agent: "agent",
        conversation: "partition", retired: true,
    };
    let exact_receipt = TransferReceiptEvidence {
        requested_owner: "owner", requested_source: "source", requested_source_generation: 1,
        requested_source_agent: "agent", recorded_source_conversation: "partition",
        requested_destination_generation: 2, destination_generation: 2,
        destination_agent: "successor", destination_worktree: "worktree",
    };
    let accepted = transfer_receipt_matches(exact_receipt, exact_source);
    let live = transfer_receipt_matches(exact_receipt, TransferSource { retired: false, ..exact_source });
    let wrong_generation = transfer_receipt_matches(
        TransferReceiptEvidence { destination_generation: 3, ..exact_receipt }, exact_source,
    );
    let same_agent = transfer_receipt_matches(
        TransferReceiptEvidence { destination_agent: "agent", ..exact_receipt }, exact_source,
    );
    proof {
        reveal_strlit("successor");
        reveal_strlit("worktree");
    }
    assert((actual ==> source.retired && receipt.requested_source_generation == source.generation
        && receipt.requested_source_agent@ == source.agent@
        && receipt.destination_generation == receipt.requested_destination_generation
        && receipt.destination_agent@ != source.agent@
        && receipt.destination_worktree@.len() > 0)
        && accepted && !live && !wrong_generation && !same_agent); // checks transfer_receipt_rule with check_transfer_receipt in sandbox::binding::service_tests::reset::profile_transfer_requires_exact_authority_and_retired_receipt
}

}

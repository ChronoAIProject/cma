use cma_conversation_domain::checkpoint_output::{
    checkpoint_accepted, checkpoint_accepted_rule, checkpoint_digest_rule, checkpoint_digest_valid,
    checkpoint_encoder_has_one_answer, checkpoint_output_valid, CheckpointOutput,
};
use vstd::{prelude::*, string::StringSliceAdditionalSpecFns};

verus! {

pub fn check_checkpoint_digest(upper: &str, foreign: &str, long: &str)
    requires
        upper.spec_bytes().len() == 64, forall |i: int| 0 <= i < upper@.len() ==> #[trigger] upper@[i] == 'F',
        foreign.spec_bytes().len() == 64, foreign@.len() > 0, foreign@[0] == 'g',
        long.spec_bytes().len() == 65,
{
    let accepted = checkpoint_digest_valid(upper);
    let other = checkpoint_digest_valid(foreign);
    let longer = checkpoint_digest_valid(long);
    assert(accepted && !other && !longer); // checks checkpoint_digest_rule with checkpoint_output_client::check_checkpoint_digest in checkpoint_output::a_stored_digest_keeps_its_length_and_alphabet
}

pub fn check_checkpoint_output(own: &str, other: &str, digest: &str)
    requires own@ != other@, checkpoint_digest_rule(digest, true),
{
    let output = CheckpointOutput { conversation_id: own, stream_id_valid: true, cursor: 1, digest };
    let none = checkpoint_output_valid(own, None);
    let kept = checkpoint_output_valid(own, Some(output));
    let foreign = checkpoint_output_valid(other, Some(output));
    let unreadable = checkpoint_output_valid(own, Some(CheckpointOutput { conversation_id: own, stream_id_valid: false, cursor: 1, digest }));
    let start = checkpoint_output_valid(own, Some(CheckpointOutput { conversation_id: own, stream_id_valid: true, cursor: 0, digest }));
    assert(none && kept && !foreign && !unreadable && !start); // checks checkpoint_output_rule with checkpoint_output_client::check_checkpoint_output in checkpoint_output::a_stored_output_belongs_to_its_checkpoint
}

pub fn check_checkpoint_accepted(own: &str, other: &str, digest: &str)
    requires own@ != other@, checkpoint_digest_rule(digest, true),
{
    let output = CheckpointOutput { conversation_id: own, stream_id_valid: true, cursor: 1, digest };
    let encode = || -> (bytes: Option<usize>) ensures bytes == Some(8_388_608usize) { Some(8_388_608) };
    proof {
        assert(encode.requires(()));
        assert(encode.ensures((), Some(8_388_608usize)));
        assert forall |first: Option<usize>, second: Option<usize>|
            #[trigger] encode.ensures((), first) && #[trigger] encode.ensures((), second)
            implies first == second by {}
    }
    let largest = checkpoint_accepted(own, Some(output), encode);
    let encode = || -> (bytes: Option<usize>) ensures bytes == Some(8_388_609usize) { Some(8_388_609) };
    proof {
        assert(encode.requires(()));
        assert(encode.ensures((), Some(8_388_609usize)));
        assert forall |first: Option<usize>, second: Option<usize>|
            #[trigger] encode.ensures((), first) && #[trigger] encode.ensures((), second)
            implies first == second by {}
    }
    let larger = checkpoint_accepted(own, Some(output), encode);
    let encode = || -> (bytes: Option<usize>) ensures bytes == None::<usize> { None };
    proof {
        assert(encode.requires(()));
        assert(encode.ensures((), None::<usize>));
        assert forall |first: Option<usize>, second: Option<usize>|
            #[trigger] encode.ensures((), first) && #[trigger] encode.ensures((), second)
            implies first == second by {}
    }
    let unencoded = checkpoint_accepted(own, None, encode);
    // This encoder may never run, so the call is only allowed because a foreign output is refused first.
    let foreign = checkpoint_accepted(other, Some(output), || -> (bytes: Option<usize>) requires false { Some(1) });
    assert(largest && !larger && !unencoded && !foreign); // checks checkpoint_accepted_rule with checkpoint_output_client::check_checkpoint_accepted in checkpoint_output::a_stored_checkpoint_is_at_most_eight_mebibytes
    let vague = || -> (bytes: Option<usize>) ensures true { None };
    proof {
        assert(vague.ensures((), None::<usize>));
        assert(vague.ensures((), Some(1usize)));
        assert(!checkpoint_encoder_has_one_answer(own, None, vague));
    }
}

proof fn checkpoint_results_agree<E: FnOnce() -> Option<usize>>(
    conversation_id: &str, output: Option<CheckpointOutput<'_>>, encode: E, first: bool, second: bool,
)
    requires
        checkpoint_encoder_has_one_answer(conversation_id, output, encode),
        checkpoint_accepted_rule(conversation_id, output, encode, first),
        checkpoint_accepted_rule(conversation_id, output, encode, second),
    ensures first == second,
{
}

}

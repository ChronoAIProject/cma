use cma_core_store::agent_commands::interrupting_message::rules::{
    pair_message, stored_pair, PairMessage, StoredPair,
};
use vstd::prelude::*;

verus! {
    pub fn half_a_pair_belongs_to_another_request(unused_key: bool) {
        let both = stored_pair(true, true, unused_key);
        let control = stored_pair(true, false, unused_key);
        let message = stored_pair(false, true, unused_key);
        let neither = stored_pair(false, false, unused_key);
        assert(both == StoredPair::Repeat && control == StoredPair::Conflict && message == StoredPair::Conflict && (neither == StoredPair::New) == unused_key && (neither == StoredPair::Conflict) == !unused_key); // checks stored_pair_rule with interrupting_message_client::half_a_pair_belongs_to_another_request in interrupting_message::half_a_pair_belongs_to_another_request
    }

    pub fn a_repeated_pair_reads_its_stored_message() {
        let created = pair_message(false, true);
        let repeated = pair_message(true, false);
        let lost = pair_message(false, false);
        let second = pair_message(true, true);
        assert(created == PairMessage::Reserved && repeated == PairMessage::Repeat && lost == PairMessage::Conflict && second == PairMessage::Conflict); // checks pair_message_rule with interrupting_message_client::a_repeated_pair_reads_its_stored_message in interrupting_message::a_repeated_pair_reads_its_stored_message
    }
}

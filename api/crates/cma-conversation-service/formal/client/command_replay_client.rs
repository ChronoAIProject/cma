use cma_conversation_service::agent_command_service::admission_rules::{Owner, Work};
use cma_conversation_service::agent_command_service::reading_rules::Holder;
use cma_conversation_service::agent_command_service::replay_rules::{
    logs_phase, lower_hex, observation_hash, same_window, steering_command, turn_command, Dispatched, StartedTurn, SteeringMessage,
};
use vstd::prelude::*;

verus! {
    pub fn a_window_has_one_agent(text: &str) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let same = same_window(text, text, text, text);
        let other = same_window("a", text, "b", text);
        let created = same_window(text, "a", text, "b");
        assert(same && !other && !created); // checks same_window_rule with command_replay_client::a_window_has_one_agent in command_service_rules::a_window_has_one_agent
    }

    pub fn a_turn_has_one_message(text: &str) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let holder = Holder { agent: text, owner: Owner { person: true, subject: text } };
        let saved = Dispatched { command: text, holder, work: Work::Message, response: Some(text), target_turn: None, claimed_command: text, claimed_agent: text, operation: 7, turn: 7, fenced_at: text };
        let seen = StartedTurn { command: text, holder, turn: 7, sequence: 7, appended_at: text };
        let own = turn_command(saved, seen);
        let steer = turn_command(Dispatched { work: Work::Steer, ..saved }, seen);
        let turn = turn_command(Dispatched { turn: 8, ..saved }, seen);
        let sequence = turn_command(saved, StartedTurn { sequence: 8, ..seen });
        let owner = turn_command(Dispatched { holder: Holder { owner: Owner { person: false, subject: text }, ..holder }, ..saved }, seen);
        let command = turn_command(Dispatched { command: "a", claimed_command: "b", ..saved }, StartedTurn { command: "b", ..seen });
        let claim = turn_command(Dispatched { command: "b", claimed_command: "a", ..saved }, StartedTurn { command: "b", ..seen });
        let agent = turn_command(Dispatched { holder: Holder { agent: "b", ..holder }, claimed_agent: "a", ..saved }, StartedTurn { holder: Holder { agent: "b", ..holder }, ..seen });
        let time = turn_command(Dispatched { fenced_at: "a", ..saved }, StartedTurn { appended_at: "b", ..seen });
        assert(own && !steer && !turn && !sequence && !owner && !command && !claim && !agent && !time); // checks turn_command_rule with command_replay_client::a_turn_has_one_message in command_service_rules::a_turn_has_one_message
    }

    pub fn a_steering_names_an_earlier_turn(text: &str) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let holder = Holder { agent: text, owner: Owner { person: true, subject: text } };
        let saved = Dispatched { command: text, holder, work: Work::Steer, response: None, target_turn: Some(7), claimed_command: text, claimed_agent: text, operation: 9, turn: 7, fenced_at: text };
        let seen = SteeringMessage { holder, operation: 9, appended_at: text };
        let own = steering_command(saved, seen);
        let message = steering_command(Dispatched { work: Work::Message, ..saved }, seen);
        let response = steering_command(Dispatched { response: Some(text), ..saved }, seen);
        let operation = steering_command(Dispatched { operation: 10, ..saved }, seen);
        let itself = steering_command(Dispatched { turn: 9, target_turn: Some(9), ..saved }, seen);
        let unbound = steering_command(Dispatched { target_turn: None, ..saved }, seen);
        let other = steering_command(Dispatched { target_turn: Some(6), ..saved }, seen);
        let owner = steering_command(Dispatched { holder: Holder { owner: Owner { person: false, subject: text }, ..holder }, ..saved }, seen);
        let claim = steering_command(Dispatched { command: "a", claimed_command: "b", ..saved }, seen);
        let agent = steering_command(Dispatched { holder: Holder { agent: "b", ..holder }, claimed_agent: "a", ..saved }, SteeringMessage { holder: Holder { agent: "b", ..holder }, ..seen });
        let time = steering_command(Dispatched { fenced_at: "a", ..saved }, SteeringMessage { appended_at: "b", ..seen });
        assert(own && !message && !response && !operation && !itself && !unbound && !other && !owner && !claim && !agent && !time); // checks steering_command_rule with command_replay_client::a_steering_names_an_earlier_turn in command_service_rules::a_steering_names_an_earlier_turn
    }

    pub fn a_dropped_phase_is_silent_but_the_whole_read() {
        proof { reveal_strlit("total"); reveal_strlit("fence"); assert("total"@.len() == 5 && "total"@[0] != "fence"@[0]); }
        let done = logs_phase(true, "fence");
        let dropped = logs_phase(false, "fence");
        let whole = logs_phase(false, "total");
        assert(done && !dropped && whole); // checks logs_phase_rule with command_replay_client::a_dropped_phase_is_silent_but_the_whole_read in command_service_rules::a_dropped_phase_is_silent_but_the_whole_read
    }

    pub fn a_correlation_value_is_lower_hex(hash: &[u8]) {
        let valid = observation_hash(hash);
        assert(valid == (hash@.len() == 64 && forall|n: int| 0 <= n < hash@.len() ==> #[trigger] lower_hex(hash@[n]))); // checks observation_hash_rule with command_replay_client::a_correlation_value_is_lower_hex in command_service_rules::a_correlation_value_is_lower_hex
    }
}

use cma_conversation_service::agent_command_service::admission_rules::{Decision, Owner, Work};
use cma_conversation_service::agent_command_service::reading_rules::{
    admitted_before_agent, asks_source, controlled_response, named_response, personal_owner, read_answer, readable_receipt, reads_snapshot,
    response_review, review_item, review_page, same_actor, same_agent_creation, same_holder, same_intent, same_key, same_read,
    same_receipt_holder, shows_metadata, shows_review, Actor, Holder, Key, ReadKey, ReceiptHolder, Response,
};
use cma_conversation_service::agent_command_worker::waiting_rules::WorkState;
use vstd::prelude::*;

verus! {
    pub fn an_actor_is_a_kind_and_its_fields(text: &str) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let person = Actor::Human { subject: text };
        let client = Actor::Api { subject: text, delegation: None };
        let same = same_actor(person, person);
        let kind = same_actor(person, client);
        let other = same_actor(Actor::Human { subject: "a" }, Actor::Human { subject: "b" });
        let plain = same_actor(client, client);
        let delegated = same_actor(client, Actor::Api { subject: text, delegation: Some(text) });
        let moved = same_actor(Actor::Api { subject: text, delegation: Some("a") }, Actor::Api { subject: text, delegation: Some("b") });
        let launch = same_actor(Actor::Trigger { subject: text, launch: "a" }, Actor::Trigger { subject: text, launch: "b" });
        let launched = same_actor(Actor::Trigger { subject: text, launch: text }, Actor::Trigger { subject: text, launch: text });
        let channel = same_actor(Actor::Channel { bridge: text, grant: text, platform: text, chat: text, sender: text }, Actor::Channel { bridge: text, grant: text, platform: text, chat: text, sender: text });
        let sender = same_actor(Actor::Channel { bridge: text, grant: text, platform: text, chat: text, sender: "a" }, Actor::Channel { bridge: text, grant: text, platform: text, chat: text, sender: "b" });
        let chat = same_actor(Actor::Channel { bridge: text, grant: text, platform: text, chat: "a", sender: text }, Actor::Channel { bridge: text, grant: text, platform: text, chat: "b", sender: text });
        let platform = same_actor(Actor::Channel { bridge: text, grant: text, platform: "a", chat: text, sender: text }, Actor::Channel { bridge: text, grant: text, platform: "b", chat: text, sender: text });
        let grant = same_actor(Actor::Channel { bridge: text, grant: "a", platform: text, chat: text, sender: text }, Actor::Channel { bridge: text, grant: "b", platform: text, chat: text, sender: text });
        let bridge = same_actor(Actor::Channel { bridge: "a", grant: text, platform: text, chat: text, sender: text }, Actor::Channel { bridge: "b", grant: text, platform: text, chat: text, sender: text });
        assert(same && !kind && !other && plain && !delegated && !moved && !launch && launched && channel && !sender && !chat && !platform && !grant && !bridge); // checks same_actor_rule with command_reading_client::an_actor_is_a_kind_and_its_fields in command_service_rules::an_actor_is_a_kind_and_its_fields
    }

    pub fn a_record_has_one_agent_and_one_owner(agent: &str, subject: &str) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let held = Holder { agent, owner: Owner { person: true, subject } };
        let same = same_holder(held, held);
        let owner = same_holder(held, Holder { owner: Owner { person: false, subject }, ..held });
        let other = same_holder(Holder { agent: "a", ..held }, Holder { agent: "b", ..held });
        assert(same && !owner && !other); // checks same_holder_rule with command_reading_client::a_record_has_one_agent_and_one_owner in command_service_rules::a_record_has_one_agent_and_one_owner
    }

    pub fn a_new_agent_has_a_new_creation_time(created: &str) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let same = same_agent_creation(Some(created), created);
        let missing = same_agent_creation(None, created);
        let other = same_agent_creation(Some("a"), "b");
        assert(same && !missing && !other); // checks same_agent_creation_rule with command_reading_client::a_new_agent_has_a_new_creation_time in command_service_rules::a_new_agent_has_a_new_creation_time
    }

    pub fn a_receipt_answers_one_key(text: &str) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let same = same_key(Key { scope: text, digest: text }, Key { scope: text, digest: text });
        let scope = same_key(Key { scope: "a", digest: text }, Key { scope: "b", digest: text });
        let digest = same_key(Key { scope: text, digest: "a" }, Key { scope: text, digest: "b" });
        assert(same && !scope && !digest); // checks same_key_rule with command_reading_client::a_receipt_answers_one_key in command_service_rules::a_receipt_answers_one_key
    }

    pub fn a_control_receipt_has_one_reader(text: &str) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let holder = Holder { agent: text, owner: Owner { person: true, subject: text } };
        let held = ReceiptHolder { holder, actor: Actor::Human { subject: text }, agent_created_at: text };
        let same = same_receipt_holder(held, held);
        let actor = same_receipt_holder(held, ReceiptHolder { actor: Actor::Api { subject: text, delegation: None }, ..held });
        let owner = same_receipt_holder(held, ReceiptHolder { holder: Holder { owner: Owner { person: false, subject: text }, ..holder }, ..held });
        let created = same_receipt_holder(ReceiptHolder { agent_created_at: "a", ..held }, ReceiptHolder { agent_created_at: "b", ..held });
        assert(same && !actor && !owner && !created); // checks same_receipt_holder_rule with command_reading_client::a_control_receipt_has_one_reader in command_service_rules::a_control_receipt_has_one_reader
    }

    pub fn only_a_stop_has_a_receipt_to_read() {
        let stop = readable_receipt(Work::Interrupt);
        let message = readable_receipt(Work::Message);
        let steer = readable_receipt(Work::Steer);
        let answer = readable_receipt(Work::Answer(Decision::Abort));
        assert(stop && !message && !steer && !answer); // checks readable_receipt_rule with command_reading_client::only_a_stop_has_a_receipt_to_read in command_service_rules::only_a_stop_has_a_receipt_to_read
    }

    pub fn another_intent_is_a_conflict(text: &str) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let same = same_intent(text, text);
        let other = same_intent("a", "b");
        assert(same && !other); // checks same_intent_rule with command_reading_client::another_intent_is_a_conflict in command_service_rules::another_intent_is_a_conflict
    }

    pub fn an_earlier_agent_keeps_its_commands() {
        let before = admitted_before_agent(-1, 0);
        let same = admitted_before_agent(5, 5);
        let after = admitted_before_agent(6, 5);
        assert(before && !same && !after); // checks admitted_before_agent_rule with command_reading_client::an_earlier_agent_keeps_its_commands in command_service_rules::an_earlier_agent_keeps_its_commands
    }

    pub fn a_record_names_its_response(id: &str) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let same = named_response(Some(id), id);
        let silent = named_response(None, id);
        let other = named_response(Some("a"), "b");
        assert(same && !silent && !other); // checks named_response_rule with command_reading_client::a_record_names_its_response in command_service_rules::a_record_names_its_response
    }

    pub fn a_foreign_response_is_concealed(text: &str) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let owner = Owner { person: true, subject: text };
        let other_owner = Owner { person: false, subject: text };
        let saved = Response { id: Some(text), holder: Holder { agent: "a", owner }, work: Work::Message };
        let own = read_answer(saved, text, "a", Some(owner));
        let silent = read_answer(Response { id: None, ..saved }, text, "b", None);
        let agent = read_answer(Response { work: Work::Steer, ..saved }, text, "b", None);
        let unscoped = read_answer(saved, text, "a", None);
        let foreign = read_answer(Response { work: Work::Steer, ..saved }, text, "a", Some(other_owner));
        let control = read_answer(Response { work: Work::Interrupt, ..saved }, text, "a", Some(owner));
        assert(own is Readable && silent is Damaged && agent is Concealed && unscoped is Unscoped && foreign is Concealed && control is Damaged); // checks read_answer_rule with command_reading_client::a_foreign_response_is_concealed in command_service_rules::a_foreign_response_is_concealed
    }

    pub fn only_an_own_message_shows_controls(text: &str) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let holder = Holder { agent: text, owner: Owner { person: true, subject: text } };
        let saved = Response { id: Some("a"), holder, work: Work::Message };
        let own = controlled_response(saved, "a", holder);
        let other = controlled_response(saved, "b", holder);
        let foreign = controlled_response(saved, "a", Holder { owner: Owner { person: false, subject: text }, ..holder });
        let control = controlled_response(Response { work: Work::Interrupt, ..saved }, "a", holder);
        assert(own && !other && !foreign && !control); // checks controlled_response_rule with command_reading_client::only_an_own_message_shows_controls in command_service_rules::only_an_own_message_shows_controls
    }

    pub fn a_guest_sees_no_metadata(binding: u64) {
        let own = shows_metadata(true, None);
        let bound = shows_metadata(false, Some(binding));
        let guest = shows_metadata(false, None);
        assert(own && bound && !guest); // checks shows_metadata_rule with command_reading_client::a_guest_sees_no_metadata in command_service_rules::a_guest_sees_no_metadata
    }

    pub fn an_organization_is_no_personal_owner(subject: &str) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let own = personal_owner(Owner { person: true, subject }, subject);
        let organization = personal_owner(Owner { person: false, subject }, subject);
        let other = personal_owner(Owner { person: true, subject: "a" }, "b");
        assert(own && !organization && !other); // checks personal_owner_rule with command_reading_client::an_organization_is_no_personal_owner in command_service_rules::an_organization_is_no_personal_owner
    }

    pub fn only_the_owner_sees_a_review(subject: &str) {
        let own = shows_review(true, Owner { person: true, subject }, subject);
        let organization = shows_review(true, Owner { person: false, subject }, subject);
        let quiet = shows_review(false, Owner { person: true, subject }, subject);
        assert(own && !organization && !quiet); // checks shows_review_rule with command_reading_client::only_the_owner_sees_a_review in command_service_rules::only_the_owner_sees_a_review
    }

    pub fn a_review_page_has_bounds() {
        let first = review_page(0, 1, 4);
        let full = review_page(9_223_372_036_854_775_807, 4, 4);
        let empty = review_page(0, 0, 4);
        let long = review_page(0, 5, 4);
        let far = review_page(9_223_372_036_854_775_808, 1, 4);
        assert(first && full && !empty && !long && !far); // checks review_page_rule with command_reading_client::a_review_page_has_bounds in command_service_rules::a_review_page_has_bounds
    }

    pub fn an_ended_command_needs_no_review(text: &str) {
        let holder = Holder { agent: text, owner: Owner { person: true, subject: text } };
        let running = review_item(holder, holder, WorkState::Running, true);
        let ended = review_item(holder, holder, WorkState::Ended, true);
        let waiting = review_item(holder, holder, WorkState::Queued, false);
        let foreign = review_item(holder, Holder { owner: Owner { person: false, subject: text }, ..holder }, WorkState::Running, true);
        assert(running && !ended && !waiting && !foreign); // checks review_item_rule with command_reading_client::an_ended_command_needs_no_review in command_service_rules::an_ended_command_needs_no_review
    }

    pub fn a_second_read_finds_the_same_command(digest: &str) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let same = same_read(ReadKey { digest, target_turn: Some(3) }, ReadKey { digest, target_turn: Some(3) });
        let open = same_read(ReadKey { digest, target_turn: None }, ReadKey { digest, target_turn: None });
        let moved = same_read(ReadKey { digest, target_turn: Some(3) }, ReadKey { digest, target_turn: Some(4) });
        let bound = same_read(ReadKey { digest, target_turn: None }, ReadKey { digest, target_turn: Some(4) });
        let other = same_read(ReadKey { digest: "a", target_turn: None }, ReadKey { digest: "b", target_turn: None });
        assert(same && open && !moved && !bound && !other); // checks same_read_rule with command_reading_client::a_second_read_finds_the_same_command in command_service_rules::a_second_read_finds_the_same_command
    }

    pub fn the_source_is_compared_before_a_replay() {
        let replay = asks_source(false, true);
        let known = asks_source(true, true);
        let plain = asks_source(false, false);
        assert(replay && !known && !plain); // checks asks_source_rule with command_reading_client::the_source_is_compared_before_a_replay in command_service_rules::the_source_is_compared_before_a_replay
    }

    pub fn a_changed_source_needs_a_review(required: bool) {
        let changed = response_review(required, Some(false));
        let same = response_review(required, Some(true));
        let unasked = response_review(required, None);
        assert(changed && same == required && unasked == required); // checks response_review_rule with command_reading_client::a_changed_source_needs_a_review in command_service_rules::a_changed_source_needs_a_review
    }

    pub fn a_snapshot_serves_only_the_owner() {
        let own = reads_snapshot(true, false, false);
        let guest = reads_snapshot(false, false, false);
        let shared = reads_snapshot(true, true, false);
        let replay = reads_snapshot(true, false, true);
        assert(own && !guest && !shared && !replay); // checks reads_snapshot_rule with command_reading_client::a_snapshot_serves_only_the_owner in command_service_rules::a_snapshot_serves_only_the_owner
    }
}

use cma_core_store::sandbox_storage::agent_save::rules::*;
use vstd::prelude::*;

verus! {
    pub fn only_an_unowned_save_without_new_work_is_plain() {
        let plain = agent_save_route(AgentChange { same_timeout: true, adds_debt: false, owner_scoped: false });
        let owned = agent_save_route(AgentChange { same_timeout: true, adds_debt: false, owner_scoped: true });
        let indebted = agent_save_route(AgentChange { same_timeout: true, adds_debt: true, owner_scoped: false });
        let retimed = agent_save_route(AgentChange { same_timeout: false, adds_debt: true, owner_scoped: true });
        assert(plain is Plain && owned == AgentSaveRoute::Fenced { parent: false } && indebted == AgentSaveRoute::Fenced { parent: true } && retimed is Conflict); // checks agent_save_route_rule with agent_save_client::only_an_unowned_save_without_new_work_is_plain in agent_save::only_an_unowned_save_without_new_work_is_plain
    }

    pub fn only_a_refusing_sandbox_ends_a_save() {
        let unasked = cleanup_parent(None);
        let accepted = cleanup_parent(Some(true));
        let refused = cleanup_parent(Some(false));
        assert(unasked is Admits && accepted is Admits && refused is Refuses); // checks cleanup_parent_rule with agent_save_client::only_a_refusing_sandbox_ends_a_save in agent_save::only_a_refusing_sandbox_ends_a_save
    }

    pub fn a_save_compares_every_value_that_another_writer_owns() {
        let terms = agent_save_terms();
        assert(terms.absent@[1]@ == "channel_history_seal"@ && terms.kept@[2]@ == "record.profile"@ && terms.lineage@[1].1@ == "record.sandbox_id"@); // checks agent_save_terms_rule with agent_save_client::a_save_compares_every_value_that_another_writer_owns in agent_save::a_save_compares_every_value_that_another_writer_owns
    }

    pub fn an_empty_list_has_no_stored_field() {
        let empty = stored_list(true, 7u8);
        let listed = stored_list(false, 7u8);
        assert(empty is None && listed == Some(7u8)); // checks stored_list_rule with agent_save_client::an_empty_list_has_no_stored_field in agent_save::an_empty_list_has_no_stored_field
    }
}

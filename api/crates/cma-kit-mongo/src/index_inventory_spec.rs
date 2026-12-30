// Make the production rules and their contracts available to the external Verus client.
pub use rules::{
    batch_entries, batch_entries_rule, candidate, collation_free, cursor_entries_rule,
    entries_view, exact_candidate, index_options, index_options_rule, inventory_reply,
    inventory_reply_rule, list_indexes_plan, list_indexes_rule, observed_options_known,
    observes_yes, ordered_keys, ordered_keys_rule, pending_index, pending_index_rule, read_entries,
    strict_index, strict_index_rule, unique_candidate, IndexProbe,
};

pub use observed::required_index_inventory;

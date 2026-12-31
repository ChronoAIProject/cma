use cma_gateway::binding_admission_records::*;
use vstd::prelude::*;

verus! {
    fn admission(value: u64) {
        let bound = binding_admission_action(Some(value));
        let unbound = binding_admission_action::<u64>(None);
        assert((bound matches BindingAdmission::Fence(fence) && fence == value) && unbound is Unbound); // checks binding_admission_action_rule with binding_admission_records_client::admission in binding_admission_records::unbound_admissions_skip_database_reads
    }

    fn parent(id: &str) {
        let (field, retained) = binding_read_address(id);
        assert(field@ == "_id"@ && retained@ == id@); // checks binding_read_address_rule with binding_admission_records_client::parent in binding_documents::binding_conversation_write_pins_admission_and_revision_fence
    }

    fn document(id: &str, schema: i64) {
        let (identifier, version) = binding_document_address(id, schema);
        assert(identifier.0@ == "_id"@ && identifier.1@ == id@ && version.0@ == "document_schema_version"@ && version.1 == schema); // checks binding_document_address_rule with binding_admission_records_client::document in binding_documents::binding_document_preserves_typed_bson_and_refusal_priority
    }

    fn child(parent: &str, child: &str) {
        let accepted = binding_admission_child(parent, 9, Some(child));
        let absent = binding_admission_child(parent, 9, None);
        assert((accepted matches Some((field, binding, generation, id)) && field@ == "_id"@ && binding@ == parent@ && generation == 9 && id@ == child@) && absent.is_none()); // checks binding_admission_child_rule with binding_admission_records_client::child in binding_documents::binding_conversation_document_preserves_exact_partition_identity
    }

    fn read() {
        let decoded = binding_admission_read::<u8, u8>(Some(Ok(31)));
        let corrupt = binding_admission_read::<u8, u8>(Some(Err(12)));
        let missing = binding_admission_read::<u8, u8>(None);
        assert(decoded == Ok(31) && (corrupt matches Err(BindingReadError::Decode(12))) && (missing matches Err(BindingReadError::Missing))); // checks binding_admission_read_rule with binding_admission_records_client::read in binding_documents::binding_reader_requires_decode_then_index_then_retained_reset_state
    }

    fn unavailable(value: Result<i32, i32>) -> (code: i32)
        ensures code == if value matches Err(11) { 101i32 } else { 102i32 }
    { if matches!(value, Err(11)) { 101 } else { 102 } }

    fn aborted() {
        let domain = binding_abort_result(Ok(31), unavailable);
        let driver = binding_abort_result(Err(11), unavailable);
        assert(domain == 31 && driver == 101); // checks binding_abort_rule with binding_admission_records_client::aborted in binding_admission_records::aborted_binding_preserves_opaque_errors
    }

    fn envelope() {
        let accepted = binding_envelope(3, 7, true);
        let idle = binding_envelope(13, 17, false);
        assert(accepted.revision.0@ == "revision"@ && accepted.revision.1 == 3 && accepted.generation.0@ == "generation"@ && accepted.generation.1 == 7 && accepted.pending.0@ == "pending"@ && accepted.pending.1 && accepted.record@ == "record"@ && !idle.pending.1); // checks binding_envelope_rule with binding_admission_records_client::envelope in binding_documents::binding_document_preserves_typed_bson_and_refusal_priority
    }

    fn reset() {
        let present = binding_reset_decode::<u8, u8>(Some(Ok(31)));
        let absent = binding_reset_decode::<u8, u8>(None);
        let corrupt = binding_reset_decode::<u8, u8>(Some(Err(12)));
        assert(present == Ok(Some(31)) && absent == Ok(None) && (corrupt matches Err(reason) && reason@ == "invalid conversation reset state"@)); // checks binding_reset_decode_rule with binding_admission_records_client::reset in binding_documents::binding_reader_requires_decode_then_index_then_retained_reset_state
    }
}

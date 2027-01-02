use cma_core_store::work_schema::envelope::rules::*;
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {
    pub fn a_prepared_installation_outranks_renewed_work(renewed: bool) {
        let prepared = work_version(renewed, true);
        let work = work_version(renewed, false);
        let plain = work_version(false, false);
        assert(prepared == 4 && plain == 1 && (renewed ==> work == 3)); // checks work_version_rule as work-envelope-version with work_envelope_client::a_prepared_installation_outranks_renewed_work in work_envelope::envelope_rules_keep_every_version_marker_and_field
    }

    pub fn the_newest_field_selects_the_sandbox_version(fields: WriterFields) {
        let machine = sandbox_writer_version(WriterFields { machine_lane: true, ..fields });
        let image = sandbox_writer_version(WriterFields { machine_lane: false, image_origin: true, ..fields });
        let migration = sandbox_writer_version(WriterFields { machine_lane: false, image_origin: false, migration: true, ..fields });
        let work = sandbox_writer_version(WriterFields { machine_lane: false, image_origin: false, migration: false, renewed: true, prepared: false });
        assert(machine == 7 && image == 6 && migration == 5 && work == 3); // checks sandbox_version_rule as work-envelope-writer with work_envelope_client::the_newest_field_selects_the_sandbox_version in work_envelope::envelope_rules_keep_every_version_marker_and_field
    }

    pub fn an_unknown_version_is_never_supported(version: i64) {
        let any = version_is_supported(Some(version));
        let missing = version_is_supported(None);
        let newest = version_is_supported(Some(7));
        let two = version_is_supported(Some(2));
        assert((any ==> 1 <= version <= 7) && !missing && newest && !two); // checks supported_version_rule as work-envelope-supported with work_envelope_client::an_unknown_version_is_never_supported in work_envelope::envelope_rules_keep_every_version_marker_and_field
    }

    pub fn only_the_renewed_protocol_is_known(value: &str) {
        let any = stored_protocol(Some(value));
        let renewed = stored_protocol(Some("renewed_v1"));
        let foreign = stored_protocol(None);
        assert((any is Unknown <==> value@ != "renewed_v1"@) && renewed is Renewed && foreign is Unknown); // checks stored_protocol_rule as work-envelope-protocol with work_envelope_client::only_the_renewed_protocol_is_known in work_envelope::envelope_rules_keep_every_version_marker_and_field
    }

    pub fn a_foreign_origin_is_not_an_image(value: &str) {
        let any = stored_origin(Some(value));
        let desktop = stored_origin(Some("managed_desktop"));
        let selected = stored_origin(Some("user_selected"));
        let machine = stored_origin(Some("managed_machine"));
        let foreign = stored_origin(None);
        proof { reveal_strlit("managed_desktop"); reveal_strlit("user_selected"); reveal_strlit("managed_machine"); assert("managed_machine"@.len() == 15 && "managed_desktop"@.len() == 15 && "user_selected"@.len() == 13 && "managed_machine"@[8] == 'm' && "managed_desktop"@[8] == 'd'); }
        assert(!(any is Absent) && desktop is Image && selected is Image && machine is Machine && foreign is Unknown); // checks stored_origin_rule as work-envelope-origin with work_envelope_client::a_foreign_origin_is_not_an_image in work_envelope::envelope_rules_keep_every_version_marker_and_field
    }

    pub fn a_marker_from_another_version_is_refused(stored: StoredEnvelope) {
        let plain = StoredEnvelope { version: 1, protocol: StoredProtocol::Absent, origin: StoredOrigin::Absent, prepared: false, migration: false };
        let accepted = envelope_reading(plain);
        let renewed = envelope_reading(StoredEnvelope { protocol: StoredProtocol::Renewed, ..plain });
        let prepared = envelope_reading(StoredEnvelope { version: 4, prepared: true, ..plain });
        let machine = envelope_reading(StoredEnvelope { version: 7, origin: StoredOrigin::Machine, ..plain });
        let moved = envelope_reading(StoredEnvelope { version: 7, origin: StoredOrigin::Machine, migration: true, ..plain });
        let image = envelope_reading(StoredEnvelope { version: 6, ..plain });
        let unknown = envelope_reading(StoredEnvelope { protocol: StoredProtocol::Unknown, origin: StoredOrigin::Absent, version: 5, ..stored });
        assert(accepted is Accepted && renewed is WriterDisagrees && prepared is Accepted && machine is Accepted && moved is OriginDisagrees && image is OriginDisagrees && unknown is WriterDisagrees); // checks envelope_rule as work-envelope-reading with work_envelope_client::a_marker_from_another_version_is_refused in work_envelope::envelope_rules_keep_every_version_marker_and_field
    }

    pub fn a_paused_sandbox_projects_its_high_water(bound: u64, high_water: u64) {
        let active = generation_column(SandboxStatus::Active, Some(bound), high_water);
        let unbound = generation_column(SandboxStatus::Active, None, high_water);
        let paused = generation_column(SandboxStatus::Paused, Some(bound), high_water);
        let retired = generation_column(SandboxStatus::Retired, Some(bound), high_water);
        assert(active == GenerationColumn::Generation(bound) && unbound is Empty && paused == GenerationColumn::Generation(high_water) && retired is Unprojected); // checks generation_column_rule as work-envelope-column with work_envelope_client::a_paused_sandbox_projects_its_high_water in work_envelope::envelope_rules_keep_every_version_marker_and_field
    }

    pub fn a_present_generation_must_be_the_projected_one(expected: i64, actual: i64) {
        let compared = generation_agrees(Some(Some(expected)), StoredGeneration::Integer(actual));
        let missing = generation_agrees(Some(Some(expected)), StoredGeneration::Absent);
        let unprojected = generation_agrees(None, StoredGeneration::Integer(actual));
        let cleared = generation_agrees(Some(Some(expected)), StoredGeneration::Null);
        let unbound = generation_agrees(Some(None), StoredGeneration::Null);
        let left = generation_agrees(Some(None), StoredGeneration::Integer(actual));
        assert((compared <==> expected == actual) && missing && unprojected && !cleared && unbound && !left); // checks generation_agreement_rule as work-envelope-generation with work_envelope_client::a_present_generation_must_be_the_projected_one in work_envelope::envelope_rules_keep_every_version_marker_and_field
    }

    pub fn a_negative_or_missing_fence_is_refused() {
        let negative = stored_fence_is_valid(Some(-1));
        let missing = stored_fence_is_valid(None);
        let zero = stored_fence_is_valid(Some(0));
        assert(!negative && !missing && zero); // checks stored_fence_rule as work-envelope-fence with work_envelope_client::a_negative_or_missing_fence_is_refused in work_envelope::envelope_rules_keep_every_version_marker_and_field
    }

    pub fn a_lease_keeps_its_first_fence_in_range(operation: &str, owner: &str, fence: u64, originating: u64) {
        let any = lease_identity_is_complete(operation, owner, fence, originating);
        let named = "op_1";
        let empty = "";
        proof { reveal_strlit("op_1"); reveal_strlit(""); }
        let first = lease_identity_is_complete(named, named, 3, 3);
        let later = lease_identity_is_complete(named, named, 3, 4);
        let unnumbered = lease_identity_is_complete(named, named, 3, 0);
        let unowned = lease_identity_is_complete(named, empty, 3, 1);
        assert((any ==> 1 <= originating <= fence) && first && !later && !unnumbered && !unowned); // checks lease_identity_rule as work-envelope-lease with work_envelope_client::a_lease_keeps_its_first_fence_in_range in work_envelope::envelope_rules_keep_every_version_marker_and_field
    }

    pub fn a_blank_text_is_kept_only_where_allowed(blank_allowed: bool) {
        let blank = stored_text_is_kept(StoredText::Blank, blank_allowed);
        let text = stored_text_is_kept(StoredText::Text, blank_allowed);
        let absent = stored_text_is_kept(StoredText::Absent, blank_allowed);
        let foreign = stored_text_is_kept(StoredText::Other, blank_allowed);
        assert((blank is Some <==> blank_allowed) && (text matches Some(kept) && kept) && (absent matches Some(kept) && !kept) && foreign is None); // checks envelope_text_rule as work-envelope-text with work_envelope_client::a_blank_text_is_kept_only_where_allowed in work_envelope::envelope_rules_keep_every_version_marker_and_field
    }

    pub fn a_missing_flag_reads_as_false(value: bool) {
        let set = stored_flag_value(StoredFlag::Set(value));
        let absent = stored_flag_value(StoredFlag::Absent);
        let foreign = stored_flag_value(StoredFlag::Other);
        assert(set == Some(value) && absent == Some(false) && foreign is None); // checks stored_flag_rule as work-envelope-flag with work_envelope_client::a_missing_flag_reads_as_false in work_envelope::envelope_rules_keep_every_version_marker_and_field
    }

    pub fn a_newer_version_filter_stays_exact(version: i64) {
        let any = version_is_widened(Some(version));
        let missing = version_is_widened(None);
        assert((any <==> version == 1) && !missing); // checks widened_version_rule as work-envelope-widened with work_envelope_client::a_newer_version_filter_stays_exact in work_envelope::envelope_rules_keep_every_version_marker_and_field
    }

    pub fn other_collections_keep_their_own_schema(collection: &str) {
        let any = collection_has_envelope(collection);
        let sandboxes = collection_has_envelope("sandboxes");
        let workspaces = collection_has_envelope("workspaces");
        assert((any ==> collection@ == "sandboxes"@ || collection@ == "workspaces"@) && sandboxes && workspaces); // checks envelope_collection_rule as work-envelope-collection with work_envelope_client::other_collections_keep_their_own_schema in work_envelope::envelope_rules_keep_every_version_marker_and_field
    }

    pub fn a_lease_without_a_kind_or_phase_is_refused() {
        let both = names_kind_and_phase(true, true);
        let kind = names_kind_and_phase(true, false);
        let phase = names_kind_and_phase(false, true);
        assert(both && !kind && !phase); // checks lease_fields_rule as work-envelope-lease-fields with work_envelope_client::a_lease_without_a_kind_or_phase_is_refused in joined_evidence::a_stored_lease_names_its_kind_and_its_phase
    }

    pub fn a_lifecycle_error_cannot_accept_a_record() {
        let accepted = checked_envelope_record(Ok(EnvelopeReading::Accepted), 7u64);
        let malformed = checked_envelope_record(Err("invalid work lifecycle"), 11u64);
        let origin = checked_envelope_record(Ok(EnvelopeReading::OriginDisagrees), 13u64);
        let writer = checked_envelope_record(Ok(EnvelopeReading::WriterDisagrees), 17u64);
        assert(accepted == Ok(7) && (malformed matches Err(error) && error@ == "invalid work lifecycle"@) && (origin matches Err(error) && error@ == "runtime image origin disagrees with ordinary-work envelope"@) && (writer matches Err(error) && error@ == "ordinary-work writer floor disagrees with envelope"@)); // checks checked_envelope_record_result with work_envelope_client::a_lifecycle_error_cannot_accept_a_record in work_envelope::work_envelope_does_not_interpret_malformed_lifecycle_as_missing
    }
}

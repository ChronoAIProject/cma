use cma_core_store::conversation_checkpoint_storage::rules::*;
use vstd::prelude::*;

verus! {
    fn write_fields(kind: PublicationKind) {
        let live = fields(PublicationKind::Live);
        assert(live == (Some(FieldWrite::Lease), FieldWrite::Checkpoint)); // checks live_checkpoint_fields_rule with conversation_checkpoint_storage_client::write_fields in conversation_checkpoint_storage::live_publication_installs_the_lease_before_the_checkpoint
        let settlement = fields(PublicationKind::Settlement);
        assert(settlement.0.is_none() && settlement.1 == FieldWrite::Checkpoint);
        let result = fields(kind);
        assert(result.1 == FieldWrite::Checkpoint);
        assert((result.0 == Some(FieldWrite::Lease)) <==> (kind == PublicationKind::Live));
        assert(result.0.is_none() <==> kind == PublicationKind::Settlement);
    }

    fn generation(checkpoint: CheckpointAnchor<'_>, successor: SuccessorAnchor<'_>, target: u64) {
        let stored = CheckpointAnchor {
            conversation: "conversation",
            generation: 8,
            turn: Some(5),
            sequence: 12,
        };
        let current = SuccessorAnchor {
            conversation: Some("conversation"),
            generation: Some(8),
            turn: Some(5),
            sequence: 12,
        };
        let changed = may_reopen(stored, current, 7);
        assert(!changed); // checks reopened_stream_rule with conversation_checkpoint_storage_client::generation in conversation_checkpoint_storage::stream_carry_requires_matching_validated_generation
        let exact = may_reopen(stored, current, 8);
        assert(exact);
        let allowed = may_reopen(checkpoint, successor, target);
        if allowed {
            assert(checkpoint.generation == target && successor.generation == Some(target));
            assert(successor.turn == checkpoint.turn && successor.sequence == checkpoint.sequence);
            assert(successor.conversation.is_some());
            assert(successor.conversation.unwrap()@ == checkpoint.conversation@);
        }
    }

    fn metadata(sequence: i64, generation: Option<u64>, operators: &[&str]) {
        proof! {
            reveal_strlit("$unset");
            reveal_strlit("$UNSET");
        }
        let replay = checkpoint_metadata_plan(62, Some(8), &["$inc"]);
        assert(!replay.history_seal_exists); // checks checkpoint_metadata_rule with conversation_checkpoint_storage_client::metadata in conversation_checkpoint_storage::metadata_write_fences_attached_or_exact_detached_clear
        assert(replay.sequence_field@ == "record.conversation.last_seq"@);
        assert(replay.history_seal_field@ == "channel_history_seal"@);
        assert(replay.sequence == 62 && replay.target == CheckpointWriteTarget::Attached(8));

        let clear_operators = ["$set", "$unset"];
        let clear = checkpoint_metadata_plan(62, None, &clear_operators);
        assert(clear_operators@[1]@ == "$unset"@);
        assert(match clear.target {
            CheckpointWriteTarget::DetachedClear { null_generation_field } =>
                null_generation_field@ == "record.conversation.runtime_generation"@,
            _ => false,
        });
        let upper_operators = ["$UNSET"];
        let uppercase = checkpoint_metadata_plan(62, None, &upper_operators);
        assert forall|i: int| 0 <= i < upper_operators@.len()
            implies (#[trigger] upper_operators@[i])@ != "$unset"@ by {
                assert(i == 0);
            }
        assert(uppercase.target == CheckpointWriteTarget::Conflict);
        let attached = checkpoint_metadata_plan(62, Some(8), &["$unset"]);
        assert(attached.target == CheckpointWriteTarget::Attached(8));

        let actual = checkpoint_metadata_plan(sequence, generation, operators);
        assert(actual.sequence == sequence && !actual.history_seal_exists);
        if let CheckpointWriteTarget::Attached(observed) = actual.target {
            assert(generation == Some(observed));
        }
    }

    fn observation(observed: CheckpointWriteObservation) {
        let excess = checkpoint_write_accepted(CheckpointWriteObservation::Detached(2));
        assert(!excess); // checks checkpoint_write_observation_rule with conversation_checkpoint_storage_client::observation in conversation_checkpoint_storage::metadata_write_requires_an_applied_guard_or_one_match
        let exact = checkpoint_write_accepted(CheckpointWriteObservation::Detached(1));
        assert(exact);
        let held = checkpoint_write_accepted(CheckpointWriteObservation::Guarded(false));
        assert(!held);
        let applied = checkpoint_write_accepted(CheckpointWriteObservation::Guarded(true));
        assert(applied);
        let actual = checkpoint_write_accepted(observed);
        assert(actual == (observed == CheckpointWriteObservation::Guarded(true)
            || observed == CheckpointWriteObservation::Detached(1)));
    }

    fn carry(stored: Option<u64>, successor: Option<u64>) {
        let cleared = checkpoint_carry(Some(12u64), |_: u64| -> (next: Option<u64>)
            ensures next.is_none()
        { None });
        assert(cleared == CheckpointCarry::Write(None)); // checks checkpoint_carry_rule with conversation_checkpoint_storage_client::carry in conversation_checkpoint_storage::checkpoint_carry_writes_the_exact_successor_or_clears
        let absent = checkpoint_carry(None, |_: u64| -> (next: Option<u64>)
            requires false
        { None });
        assert(absent == CheckpointCarry::Skip);
        let carried = checkpoint_carry(Some(17u64), |original: u64| -> (next: Option<u64>)
            ensures next == Some(original)
        { Some(original) });
        assert(carried == CheckpointCarry::Write(Some(17)));
        let plan = checkpoint_carry(stored, |_: u64| -> (next: Option<u64>)
            ensures next == successor
        { successor });
        assert(plan is Skip <==> stored.is_none());
        if let CheckpointCarry::Write(checkpoint) = plan {
            assert(stored.is_some() && checkpoint == successor);
        }
    }

    fn update(checkpoint: Option<u64>) {
        let cleared = checkpoint_update::<u64>(None);
        let ghost clears_checkpoint_first = match cleared {
            CheckpointUpdate::Clear { fields, .. } => fields@[0]@ == "agent_message_checkpoint"@,
            _ => false,
        };
        assert(clears_checkpoint_first); // checks checkpoint_update_rule with conversation_checkpoint_storage_client::update in conversation_checkpoint_storage::metadata_update_installs_original_or_clears_both_fields

        let installed = checkpoint_update(Some(17u64));
        assert(match installed {
            CheckpointUpdate::Install { operator, checkpoint } => operator@ == "$set"@ && checkpoint == 17,
            _ => false,
        });
        let actual = checkpoint_update(checkpoint);
        match actual {
            CheckpointUpdate::Install { operator, checkpoint: value } => {
                assert(checkpoint == Some(value));
                assert(operator@ == "$set"@);
            }
            CheckpointUpdate::Clear { operator, fields, value } => {
                assert(checkpoint.is_none());
                assert(operator@ == "$unset"@ && value@ == ""@);
                assert(fields@[0]@ == "agent_message_checkpoint"@);
                assert(fields@[1]@ == "agent_message_checkpoint_lease"@);
            }
        }
    }

    fn agent_lookup(id: &str) {
        let plan = checkpoint_agent_lookup("agt-exact");
        assert(plan.field@ == "_id"@); // checks checkpoint_agent_lookup_rule with conversation_checkpoint_storage_client::agent_lookup in conversation_checkpoint_storage::checkpoint_agent_lookup_uses_only_the_requested_agent_id
        assert(plan.id@ == "agt-exact"@);
        let actual = checkpoint_agent_lookup(id);
        assert(actual.field@ == "_id"@ && actual.id@ == id@);
    }

    fn lookup_mode<Row>(row: Option<Row>, mode: CheckpointLookupMode) {
        let missing = checkpoint_lookup::<u64>(CheckpointLookupMode::WriteGuarded, None);
        assert(missing is MissingWriteTarget); // checks checkpoint_lookup_rule with conversation_checkpoint_storage_client::lookup_mode in conversation_checkpoint_storage::missing_checkpoint_read_is_optional_but_the_guarded_write_needs_a_row
        let absent = checkpoint_lookup::<u64>(CheckpointLookupMode::ReadSnapshot, None);
        assert(absent is Absent);
        let found = checkpoint_lookup(CheckpointLookupMode::WriteGuarded, Some(17u64));
        assert(match &found { CheckpointLookup::UseRow(value) => *value == 17, _ => false });
        let actual = checkpoint_lookup(mode, row);
        assert(actual is Absent ==> row.is_none() && mode == CheckpointLookupMode::ReadSnapshot);
        assert(actual is MissingWriteTarget ==> row.is_none() && mode == CheckpointLookupMode::WriteGuarded);
        assert(actual is UseRow <==> row.is_some());
    }

    fn decode_checkpoint<T, E>(field: Option<Result<T, E>>) {
        let malformed = checkpoint_decode::<u64, u8>(Some(Err(9)));
        assert(malformed matches Err(error) && error@ == "invalid agent message checkpoint"@); // checks checkpoint_decode_rule with conversation_checkpoint_storage_client::decode_checkpoint in conversation_checkpoint_storage::missing_checkpoint_differs_from_explicit_null
        let absent = checkpoint_decode::<u64, u8>(None);
        assert(absent == Ok(None));
        let valid = checkpoint_decode::<u64, u8>(Some(Ok(17)));
        assert(valid == Ok(Some(17)));
        let actual = checkpoint_decode(field);
        assert(actual.is_err() <==> field matches Some(Err(_)));
        assert(actual == Ok(None) <==> field.is_none());
        if let Ok(Some(value)) = actual {
            assert(field == Some(Ok(value)));
        }
    }

    fn encoded_field<T, E>(encoded: Result<T, E>) {
        let installed = checkpoint_encoded_field::<u64, u8>(Ok(17));
        assert(installed matches Ok((field, value)) && field@ == "agent_message_checkpoint"@ && value == 17); // checks checkpoint_encoded_field_rule with conversation_checkpoint_storage_client::encoded_field in conversation_checkpoint_storage::encoding_sets_only_the_checkpoint_or_preserves_the_error
        let refused = checkpoint_encoded_field::<u64, u8>(Err(9));
        assert(refused == Err(9));
        let actual = checkpoint_encoded_field(encoded);
        match actual {
            Ok((field, value)) => assert(field@ == "agent_message_checkpoint"@ && encoded == Ok(value)),
            Err(error) => assert(encoded == Err(error)),
        }
    }

    fn snapshot_pair(row: u64, agent_error: u16, checkpoint_error: u16) {
        let refused = checkpoint_snapshot_pair(
            &17u64,
            |_: &u64| -> (result: Result<u64, u16>) ensures result == Err(5u16) { Err(5) },
            |_: &u64| -> (result: Result<Option<u64>, u16>) requires false { Err(9) },
        );
        assert(refused == Err(5)); // checks checkpoint_snapshot_pair_rule with conversation_checkpoint_storage_client::snapshot_pair in conversation_checkpoint_storage::snapshot_decodes_one_row_in_agent_first_order

        let original = checkpoint_snapshot_pair(
            &row,
            |value: &u64| -> (result: Result<u64, u16>) ensures result == Ok(*value) { Ok(*value) },
            |value: &u64| -> (result: Result<Option<u64>, u16>) ensures result == Ok(Some(*value)) { Ok(Some(*value)) },
        );
        assert(original == Ok((row, Some(row))));

        let first = checkpoint_snapshot_pair(
            &row,
            |_: &u64| -> (result: Result<u64, u16>) ensures result == Err(agent_error) { Err(agent_error) },
            |_: &u64| -> (result: Result<Option<u64>, u16>) requires false { Err(checkpoint_error) },
        );
        assert(first == Err(agent_error));
        let second = checkpoint_snapshot_pair(
            &row,
            |value: &u64| -> (result: Result<u64, u16>) ensures result == Ok(*value) { Ok(*value) },
            |_: &u64| -> (result: Result<Option<u64>, u16>) ensures result == Err(checkpoint_error) { Err(checkpoint_error) },
        );
        assert(second == Err(checkpoint_error));
    }

    fn snapshot_projection<C, E>(snapshot: Result<Option<Option<C>>, E>) {
        let refused = checkpoint_snapshot_projection::<u64, u16>(Err(9));
        assert(refused == Err(9)); // checks checkpoint_snapshot_projection_rule with conversation_checkpoint_storage_client::snapshot_projection in conversation_checkpoint_storage::checkpoint_only_read_preserves_the_snapshot_outcome
        let absent = checkpoint_snapshot_projection::<u64, u16>(Ok(None));
        let empty = checkpoint_snapshot_projection::<u64, u16>(Ok(Some(None)));
        let retained = checkpoint_snapshot_projection::<u64, u16>(Ok(Some(Some(17))));
        assert(absent == Ok(None) && empty == Ok(None) && retained == Ok(Some(17)));

        let result = checkpoint_snapshot_projection(snapshot);
        match result {
            Ok(Some(value)) => assert(snapshot == Ok(Some(Some(value)))),
            Ok(None) => assert(snapshot == Ok(None) || snapshot == Ok(Some(None))),
            Err(error) => assert(snapshot == Err(error)),
        }
    }

    fn reopen_output<T>(
        checkpoint: CheckpointAnchor<'_>, successor: SuccessorAnchor<'_>, target: u64, output: Option<T>,
    ) {
        let stored = CheckpointAnchor { conversation: "reopen", generation: 8, turn: Some(5), sequence: 12 };
        let current = SuccessorAnchor {
            conversation: Some("reopen"), generation: Some(8), turn: Some(5), sequence: 12,
        };
        let refused = reopened_output(stored, current, 7, Some(9u64));
        assert(refused.is_none()); // checks reopened_output_rule with conversation_checkpoint_storage_client::reopen_output in conversation_checkpoint_storage::reopened_output_keeps_only_the_advanced_stream
        let accepted = reopened_output(stored, current, 8, Some(9u64));
        assert(accepted == Some(9));
        let absent = reopened_output::<u64>(stored, current, 8, None);
        assert(absent.is_none());
        let result = reopened_output(checkpoint, successor, target, output);
        if let Some(value) = result {
            assert(output == Some(value));
            assert(checkpoint.generation == target && successor.generation == Some(target));
            assert(successor.turn == checkpoint.turn && successor.sequence == checkpoint.sequence);
            assert(successor.conversation matches Some(id) && id@ == checkpoint.conversation@);
        }
    }

    fn validate_read(value: u64, error: u16) {
        let refused = validate_read_checkpoint(
            Some(17u64),
            |_: &u64| -> (result: Result<(), u16>) ensures result == Err(9u16) { Err(9) },
        );
        assert(refused == Err(9)); // checks checkpoint_read_validation_rule with conversation_checkpoint_storage_client::validate_read in conversation_checkpoint_storage::retained_checkpoint_validates_only_a_present_value
        let absent = validate_read_checkpoint(
            None::<u64>,
            |_: &u64| -> (result: Result<(), u16>) requires false { Ok(()) },
        );
        assert(absent == Ok(None));
        let retained = validate_read_checkpoint(
            Some(value),
            |_: &u64| -> (result: Result<(), u16>) ensures result == Ok(()) { Ok(()) },
        );
        assert(retained == Ok(Some(value)));
        let invalid = validate_read_checkpoint(
            Some(value),
            |_: &u64| -> (result: Result<(), u16>) ensures result == Err(error) { Err(error) },
        );
        assert(invalid == Err(error));
    }

    fn encode_checkpoint(value: u64, error: u16) {
        let refused = encode_valid_checkpoint(
            &17u64,
            |_: &u64| -> (result: Result<(), u16>) ensures result == Err(9u16) { Err(9) },
            |_: &u64| -> (result: Result<u64, u16>) requires false { Ok(31) },
        );
        assert(refused == Err(9)); // checks checkpoint_write_encoding_rule with conversation_checkpoint_storage_client::encode_checkpoint in conversation_checkpoint_storage::checkpoint_write_validates_before_encoding_the_same_value
        let preserved = encode_valid_checkpoint(
            &value,
            |_: &u64| -> (result: Result<(), u16>) ensures result == Ok(()) { Ok(()) },
            |original: &u64| -> (result: Result<u64, u16>) ensures result == Ok(*original) { Ok(*original) },
        );
        assert(preserved matches Ok((field, retained))
            && field@ == "agent_message_checkpoint"@ && retained == value);
        let failed = encode_valid_checkpoint(
            &value,
            |_: &u64| -> (result: Result<(), u16>) ensures result == Ok(()) { Ok(()) },
            |_: &u64| -> (result: Result<u64, u16>) ensures result == Err(error) { Err(error) },
        );
        assert(failed == Err(error));
    }

    /// The same stored checkpoint has one plan.
    proof fn a_checkpoint_carry_has_one_answer<C, Advance: FnOnce(C) -> Option<C>>(
        stored: Option<C>, advance: Advance, one: CheckpointCarry<C>, other: CheckpointCarry<C>,
    )
        requires
            checkpoint_advance_answers_once(stored, advance),
            checkpoint_carry_rule(stored, advance, one),
            checkpoint_carry_rule(stored, advance, other),
        ensures
            one == other,
    {
    }

    /// The same row has one pair or one error.
    proof fn a_snapshot_pair_has_one_answer<
        'a, Row, A, C, E,
        AgentDecode: FnOnce(&'a Row) -> Result<A, E>, CheckpointDecode: FnOnce(&'a Row) -> Result<Option<C>, E>,
    >(
        row: &'a Row, decode_agent: AgentDecode, decode_checkpoint: CheckpointDecode,
        one: Result<(A, Option<C>), E>, other: Result<(A, Option<C>), E>,
    )
        requires
            snapshot_pair_answers_once(row, decode_agent, decode_checkpoint),
            checkpoint_snapshot_pair_rule(row, decode_agent, decode_checkpoint, one),
            checkpoint_snapshot_pair_rule(row, decode_agent, decode_checkpoint, other),
        ensures
            one == other,
    {
    }

    /// The same checkpoint is read with one result, the exact error included.
    proof fn a_read_checkpoint_has_one_answer<T, E, Validate: FnOnce(&T) -> Result<(), E>>(
        checkpoint: Option<T>, validate: Validate, one: Result<Option<T>, E>, other: Result<Option<T>, E>,
    )
        requires
            read_validation_answers_once(checkpoint, validate),
            checkpoint_read_validation_rule(checkpoint, validate, one),
            checkpoint_read_validation_rule(checkpoint, validate, other),
        ensures
            one == other,
    {
    }

    /// The same checkpoint is written as one field with one value, or refused with one error.
    proof fn a_written_checkpoint_has_one_answer<
        'a, T, B, E, Validate: FnOnce(&'a T) -> Result<(), E>, Encode: FnOnce(&'a T) -> Result<B, E>,
    >(
        checkpoint: &'a T, validate: Validate, encode: Encode, one: Result<(&str, B), E>, other: Result<(&str, B), E>,
    )
        requires
            write_encoding_answers_once(checkpoint, validate, encode),
            checkpoint_write_encoding_rule(checkpoint, validate, encode, one),
            checkpoint_write_encoding_rule(checkpoint, validate, encode, other),
        ensures
            one is Ok == other is Ok,
            one matches Ok((field, value)) ==> other matches Ok((name, also)) && field@ == name@ && value == also,
            one matches Err(error) ==> other == Err::<(&str, B), E>(error),
    {
    }
}

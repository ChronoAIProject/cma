verus! {
    pub open spec fn live_checkpoint_fields_rule(kind: PublicationKind, result: (Option<FieldWrite>, FieldWrite)) -> bool {
        result.1 == FieldWrite::Checkpoint
            && (result.0 == Some(FieldWrite::Lease) <==> kind == PublicationKind::Live)
            && (result.0.is_none() <==> kind == PublicationKind::Settlement)
    }

    pub open spec fn reopened_stream_rule(
        checkpoint: CheckpointAnchor, successor: SuccessorAnchor, target: u64, result: bool,
    ) -> bool {
        result <==> successor.conversation.is_some()
            && successor.conversation.unwrap()@ == checkpoint.conversation@
            && (successor.generation, successor.turn, successor.sequence)
                == (Some(target), checkpoint.turn, checkpoint.sequence)
            && checkpoint.generation == target
    }

    pub open spec fn checkpoint_metadata_rule(
        sequence: i64, generation: Option<u64>, operators: Seq<&str>, plan: CheckpointMetadataPlan,
    ) -> bool {
        let unset = exists|i: int| 0 <= i < operators.len() && (#[trigger] operators[i])@ == "$unset"@;
        plan.sequence_field@ == "record.conversation.last_seq"@
            && plan.sequence == sequence
            && plan.history_seal_field@ == "channel_history_seal"@
            && !plan.history_seal_exists
            && match plan.target {
                CheckpointWriteTarget::Attached(observed) => generation == Some(observed),
                CheckpointWriteTarget::DetachedClear { null_generation_field } =>
                    generation.is_none() && unset && null_generation_field@ == "record.conversation.runtime_generation"@,
                CheckpointWriteTarget::Conflict => generation.is_none() && !unset,
            }
    }

    pub open spec fn checkpoint_write_observation_rule(
        observation: CheckpointWriteObservation, result: bool,
    ) -> bool {
        result <==> observation == CheckpointWriteObservation::Guarded(true)
            || observation == CheckpointWriteObservation::Detached(1)
    }

    pub open spec fn checkpoint_decode_rule<T, E>(
        field: Option<Result<T, E>>, result: Result<Option<T>, &'static str>,
    ) -> bool {
        match result {
            Ok(None) => field.is_none(),
            Ok(Some(value)) => field == Some(Ok(value)),
            Err(error) => field matches Some(Err(_)) && error@ == "invalid agent message checkpoint"@,
        }
    }

    pub open spec fn checkpoint_encoded_field_rule<T, E>(
        encoded: Result<T, E>, result: Result<(&'static str, T), E>,
    ) -> bool {
        match result {
            Ok((field, value)) => field@ == "agent_message_checkpoint"@ && encoded == Ok(value),
            Err(error) => encoded == Err(error),
        }
    }

    // Only a stored checkpoint is advanced. It then has one successor, or is cleared.
    #[verifier::prophetic]
    pub open spec fn checkpoint_advance_answers_once<C, Advance: FnOnce(C) -> Option<C>>(
        stored: Option<C>, advance: Advance,
    ) -> bool {
        match stored {
            None => true,
            Some(checkpoint) => forall |one: Option<C>, other: Option<C>|
                #[trigger] advance.ensures((checkpoint,), one) && #[trigger] advance.ensures((checkpoint,), other) ==> one == other,
        }
    }

    #[verifier::prophetic]
    pub open spec fn checkpoint_carry_rule<C, Advance: FnOnce(C) -> Option<C>>(
        stored: Option<C>, advance: Advance, plan: CheckpointCarry<C>,
    ) -> bool {
        match plan {
            CheckpointCarry::Skip => stored.is_none(),
            CheckpointCarry::Write(successor) => stored matches Some(checkpoint)
                && advance.ensures((checkpoint,), successor),
        }
    }

    pub open spec fn checkpoint_update_rule<C>(checkpoint: Option<C>, result: CheckpointUpdate<C>) -> bool {
        match result {
            CheckpointUpdate::Install { operator, checkpoint: value } =>
                checkpoint == Some(value) && operator@ == "$set"@,
            CheckpointUpdate::Clear { operator, fields, value } => checkpoint.is_none()
                && operator@ == "$unset"@
                && fields@[0]@ == "agent_message_checkpoint"@
                && fields@[1]@ == "agent_message_checkpoint_lease"@
                && value@ == ""@,
        }
    }

    pub open spec fn checkpoint_agent_lookup_rule(id: &str, plan: CheckpointAgentLookup) -> bool {
        plan.field@ == "_id"@ && plan.id@ == id@
    }

    pub open spec fn checkpoint_lookup_rule<Row>(
        mode: CheckpointLookupMode, row: Option<Row>, plan: CheckpointLookup<Row>,
    ) -> bool {
        match plan {
            CheckpointLookup::UseRow(found) => row == Some(found),
            CheckpointLookup::Absent => mode == CheckpointLookupMode::ReadSnapshot && row.is_none(),
            CheckpointLookup::MissingWriteTarget => mode == CheckpointLookupMode::WriteGuarded && row.is_none(),
        }
    }

    // The Agent of a row has one reading. The checkpoint is read only after the Agent, and then has one reading too.
    #[verifier::prophetic]
    pub open spec fn snapshot_pair_answers_once<
        'a, Row, A, C, E,
        AgentDecode: FnOnce(&'a Row) -> Result<A, E>,
        CheckpointDecode: FnOnce(&'a Row) -> Result<Option<C>, E>,
    >(
        row: &'a Row, decode_agent: AgentDecode, decode_checkpoint: CheckpointDecode,
    ) -> bool {
        &&& forall |one: Result<A, E>, other: Result<A, E>|
            #[trigger] decode_agent.ensures((row,), one) && #[trigger] decode_agent.ensures((row,), other) ==> one == other
        &&& forall |agent: A| #[trigger] decode_agent.ensures((row,), Ok(agent)) ==>
            forall |one: Result<Option<C>, E>, other: Result<Option<C>, E>|
                #[trigger] decode_checkpoint.ensures((row,), one) && #[trigger] decode_checkpoint.ensures((row,), other)
                    ==> one == other
    }

    #[verifier::prophetic]
    pub open spec fn checkpoint_snapshot_pair_rule<
        'a, Row, A, C, E,
        AgentDecode: FnOnce(&'a Row) -> Result<A, E>,
        CheckpointDecode: FnOnce(&'a Row) -> Result<Option<C>, E>,
    >(
        row: &'a Row, decode_agent: AgentDecode, decode_checkpoint: CheckpointDecode,
        result: Result<(A, Option<C>), E>,
    ) -> bool {
        exists |decoded_agent: Result<A, E>|
            #[trigger] decode_agent.ensures((row,), decoded_agent)
            && match decoded_agent {
                Err(error) => result == Err(error),
                Ok(agent) => exists |decoded_checkpoint: Result<Option<C>, E>|
                    #[trigger] decode_checkpoint.ensures((row,), decoded_checkpoint)
                    && match decoded_checkpoint {
                        Ok(checkpoint) => result == Ok((agent, checkpoint)),
                        Err(error) => result == Err(error),
                    },
            }
    }

    pub open spec fn checkpoint_snapshot_projection_rule<C, E>(
        snapshot: Result<Option<Option<C>>, E>, result: Result<Option<C>, E>,
    ) -> bool {
        match result {
            Ok(Some(value)) => snapshot == Ok(Some(Some(value))),
            Ok(None) => snapshot == Ok(None) || snapshot == Ok(Some(None)),
            Err(error) => snapshot == Err(error),
        }
    }

    pub open spec fn reopened_output_rule<T>(
        checkpoint: CheckpointAnchor, successor: SuccessorAnchor, target: u64,
        output: Option<T>, result: Option<T>,
    ) -> bool {
        let same = successor.conversation matches Some(conversation)
            && conversation@ == checkpoint.conversation@
            && (successor.generation, successor.turn, successor.sequence)
                == (Some(target), checkpoint.turn, checkpoint.sequence)
            && checkpoint.generation == target;
        match result {
            Some(value) => same && output == Some(value),
            None => !same || output.is_none(),
        }
    }

    // Only a present checkpoint is validated. It then has one verdict, the exact error included.
    #[verifier::prophetic]
    pub open spec fn read_validation_answers_once<T, E, Validate: FnOnce(&T) -> Result<(), E>>(
        checkpoint: Option<T>, validate: Validate,
    ) -> bool {
        match checkpoint {
            None => true,
            Some(value) => forall |one: Result<(), E>, other: Result<(), E>|
                #[trigger] validate.ensures((&value,), one) && #[trigger] validate.ensures((&value,), other) ==> one == other,
        }
    }

    #[verifier::prophetic]
    pub open spec fn checkpoint_read_validation_rule<T, E, Validate: FnOnce(&T) -> Result<(), E>>(
        checkpoint: Option<T>, validate: Validate, result: Result<Option<T>, E>,
    ) -> bool {
        match checkpoint {
            None => result == Ok(None),
            Some(value) => exists |validation: Result<(), E>|
                #[trigger] validate.ensures((&value,), validation)
                && match validation {
                    Ok(()) => result == Ok(Some(value)),
                    Err(error) => result == Err(error),
                },
        }
    }

    // A checkpoint has one verdict. Only a valid one is encoded, and then has one encoding or one error.
    #[verifier::prophetic]
    pub open spec fn write_encoding_answers_once<
        'a, T, B, E,
        Validate: FnOnce(&'a T) -> Result<(), E>, Encode: FnOnce(&'a T) -> Result<B, E>,
    >(
        checkpoint: &'a T, validate: Validate, encode: Encode,
    ) -> bool {
        &&& forall |one: Result<(), E>, other: Result<(), E>|
            #[trigger] validate.ensures((checkpoint,), one) && #[trigger] validate.ensures((checkpoint,), other) ==> one == other
        &&& forall |valid: Result<(), E>| #[trigger] validate.ensures((checkpoint,), valid) && valid is Ok ==>
            forall |one: Result<B, E>, other: Result<B, E>|
                #[trigger] encode.ensures((checkpoint,), one) && #[trigger] encode.ensures((checkpoint,), other)
                    ==> one == other
    }

    #[verifier::prophetic]
    pub open spec fn checkpoint_write_encoding_rule<
        'a, T, B, E,
        Validate: FnOnce(&'a T) -> Result<(), E>, Encode: FnOnce(&'a T) -> Result<B, E>,
    >(
        checkpoint: &'a T, validate: Validate, encode: Encode, result: Result<(&str, B), E>,
    ) -> bool {
        exists |validation: Result<(), E>| #[trigger] validate.ensures((checkpoint,), validation)
            && match validation {
                Err(error) => result == Err(error),
                Ok(()) => exists |encoded: Result<B, E>| #[trigger] encode.ensures((checkpoint,), encoded)
                    && checkpoint_encoded_field_rule(encoded, result),
            }
    }
}

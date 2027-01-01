use vstd::string::StringSliceAdditionalSpecFns;

verus! {
    pub open spec fn title_completion_settled_rule(
        source: Source, terminal_fallback: bool, settled: bool,
    ) -> bool {
        !settled <==> source == Source::Fallback && !terminal_fallback
    }

    pub open spec fn title_set_at_rule(recorded: Option<&str>, created: &str, selected: &str) -> bool {
        &&& recorded.is_some() ==> selected@ == recorded.unwrap()@
        &&& recorded.is_none() ==> selected@ == created@
    }

    pub open spec fn title_stored_source_rule(stored: Option<&str>, result: Result<Source, ()>) -> bool {
        let value = match stored {
            Some(name) => Some(name@),
            None => None,
        };
        &&& (value.is_none() || value == Some("user"@)) ==> result == Ok(Source::User)
        &&& value == Some("generated"@) ==> result == Ok(Source::Generated)
        &&& value == Some("fallback"@) ==> result == Ok(Source::Fallback)
        &&& (value.is_some() && value != Some("user"@) && value != Some("generated"@)
            && value != Some("fallback"@)) ==> result is Err
    }

    pub open spec fn title_retry_metadata_rule<Time>(
        count: Result<Option<i64>, ()>, next_at: Result<Option<Time>, ()>,
        settled: Result<Option<bool>, ()>, maximum: u32,
        result: Result<TitleRetryCoordinates<Time>, ()>,
    ) -> bool {
        let raw_count: int = match count {
            Ok(Some(value)) => value as int,
            Ok(None) => 0,
            Err(()) => -1,
        };
        let valid = 0 <= raw_count <= maximum && next_at is Ok && settled is Ok;
        &&& (result is Ok) <==> valid
        &&& (result is Ok) ==> {
            let metadata = result->Ok_0;
            &&& metadata.attempts as int == raw_count
            &&& metadata.next_at == next_at->Ok_0
            &&& metadata.settled == (settled->Ok_0 == Some(true))
        }
    }

    pub open spec fn title_claim_columns_rule<Time>(
        completion: bool, columns: TitleClaimColumns<Time>,
        result: Result<TitleClaimRecord<Time>, ()>,
    ) -> bool {
        let only_token = columns.holder.is_none() && columns.mode.is_none()
            && columns.acquired.is_none() && columns.expires.is_none();
        let user = completion && only_token && columns.token.is_some()
            && 0 < columns.token.unwrap()@.len()
            && vstd::utf8::encode_utf8(columns.token.unwrap()@).len() <= 256;
        let complete = columns.holder.is_some() && columns.token.is_some()
            && columns.mode.is_some() && columns.acquired.is_some() && columns.expires.is_some();
        match result {
            Ok(TitleClaimRecord::Absent) => only_token && columns.token.is_none(),
            Ok(TitleClaimRecord::UserToken(token)) => user && columns.token == Some(token),
            Ok(TitleClaimRecord::Claim { holder, token, mode, acquired, expires }) =>
                columns.holder == Some(holder) && columns.token == Some(token)
                && columns.mode == Some(mode) && columns.acquired == Some(acquired)
                && columns.expires == Some(expires),
            Err(()) => !(only_token && columns.token.is_none()) && !user && !complete,
        }
    }

    pub open spec fn title_stored_claim_mode_rule(
        holder: &str, token: &str, mode: &str, acquired: i64, expires: i64,
        span: i64, result: Option<ClaimMode>,
    ) -> bool {
        let valid = holder.spec_bytes().len() <= 256
            && (exists |i: int| 0 <= i < holder@.len() && !(#[trigger] holder@[i]).is_whitespace())
            && 0 < token@.len() && token.spec_bytes().len() <= 256
            && expires as int - acquired as int == span;
        match result {
            Some(ClaimMode::Generate) => valid && mode@ == "generate"@,
            Some(ClaimMode::FallbackOnly) => valid && mode@ == "fallback_only"@,
            None => !valid || (mode@ != "generate"@ && mode@ != "fallback_only"@),
        }
    }
    pub open spec fn title_claim_identity_rule(
        stored: &ClaimIdentity, requested: &ClaimIdentity, result: bool,
    ) -> bool {
        result <==> (stored.holder@ == requested.holder@
            && stored.token@ == requested.token@
            && stored.mode == requested.mode
            && stored.acquired_ms == requested.acquired_ms
            && stored.expires_ms == requested.expires_ms)
    }

    pub open spec fn title_request_identity_rule(
        stored_holder: &str, stored_token: &str, requested_holder: &str, requested_token: &str,
        matched: bool,
    ) -> bool {
        matched <==> (stored_holder@ == requested_holder@ && stored_token@ == requested_token@)
    }

    pub open spec fn title_settlement_rule(
        existing: Option<Source>, mutation: Mutation, result: Settlement,
    ) -> bool {
        match mutation {
            Mutation::User => ((result == Settlement::Proceed && existing.is_none())
                || (result == Settlement::AlreadySet && existing.is_some())),
            Mutation::Automatic { effect, proposed, source, requested, completion, lease } => {
                let completed = completion.is_some()
                    && title_claim_identity_rule(&completion.unwrap(), &requested, true);
                let lease_matches = lease.is_some()
                    && title_claim_identity_rule(&lease.unwrap(), &requested, true);
                let mode = requested.mode;
                let publish = !completed && (existing.is_none() || existing == Some(Source::Fallback))
                    && lease_matches
                    && (mode == ClaimMode::FallbackOnly ==> source == Source::Fallback)
                    && match effect {
                        Effect::Legacy => true,
                        Effect::Ready => source == Source::Fallback,
                        Effect::Unresolved => source == Source::Fallback && mode == ClaimMode::FallbackOnly,
                        Effect::Accepted(accepted) => source == Source::Generated && accepted@ == proposed@,
                    };
                &&& (result == Settlement::Proceed <==> publish)
                &&& (result == Settlement::Automatic(true) <==> completed)
                &&& (result == Settlement::Automatic(false) <==> !completed && !publish)
            },
        }
    }

    pub open spec fn title_projection_rule(retained: Option<&str>, projected: TitleProjection, accepted: bool) -> bool {
        let agrees = match projected {
            TitleProjection::Missing => true,
            TitleProjection::Null => retained.is_none(),
            TitleProjection::Text(text) => retained.is_some() && retained.unwrap()@ == text@,
            TitleProjection::Other => false,
        };
        accepted <==> agrees
    }

    pub open spec fn stored_title_authority_rule(
        source: Source, attempted: bool, has_lease: bool, completed: Option<ClaimMode>, allowed: bool,
    ) -> bool {
        allowed <==> !has_lease && (
            source == Source::User && completed.is_none()
            || source != Source::User && attempted && completed.is_some()
                && (source == Source::Fallback || completed == Some(ClaimMode::Generate))
        )
    }

    pub open spec fn title_empty_metadata_rule(source: bool, set_at: bool, completed: bool, user_token: bool, allowed: bool) -> bool {
        allowed <==> !source && !set_at && !completed && !user_token
    }

    pub open spec fn title_user_token_rule<T>(
        source: Option<Source>, token: Option<T>, result: Result<Option<T>, ()>,
    ) -> bool {
        let user = source == Some(Source::User);
        let foreign = source.is_some() && !user && token.is_some();
        &&& user ==> result == Ok(token)
        &&& foreign ==> result == Err(())
        &&& !user && !foreign ==> result == Ok(None)
    }

    pub open spec fn title_attempted_lease_rule(lease: bool, attempted: bool, allowed: bool) -> bool {
        allowed <==> (lease ==> attempted)
    }

    pub open spec fn title_effect_envelope_rule<T>(
        floor: TitleEffectFloor, custody: TitleEffectCustody<T>, selected: TitleEffectEnvelope<T>,
    ) -> bool {
        let legacy = floor == TitleEffectFloor::Missing && custody is Missing;
        let ready = floor == TitleEffectFloor::Int32(1) && custody is Null;
        let retained = floor == TitleEffectFloor::Int32(2) && custody is Document;
        match selected {
            TitleEffectEnvelope::Legacy => legacy,
            TitleEffectEnvelope::Ready => ready,
            TitleEffectEnvelope::Decode(value) => retained && custody == TitleEffectCustody::Document(value),
            TitleEffectEnvelope::Corrupt => !legacy && !ready && !retained,
        }
    }

    pub open spec fn title_effect_marker_rule(fields: usize, version: Option<i32>, unresolved: Option<bool>, unknown: bool) -> bool {
        unknown <==> (fields, version, unresolved) == (2usize, Some(1i32), Some(true))
    }

    pub open spec fn title_effect_bytes_rule(bytes: usize, allowed: bool) -> bool {
        allowed <==> bytes <= 4096
    }

    pub open spec fn title_effect_binding_rule(version: u32, intent_agent: &str, outer_agent: Option<&str>, bound: bool) -> bool {
        bound <==> version == 1 && outer_agent.is_some() && outer_agent.unwrap()@ == intent_agent@
    }

    pub open spec fn title_regeneration_read_rule(source: Option<Source>, read: bool) -> bool {
        read <==> source == Some(Source::Fallback)
    }

    pub open spec fn title_regeneration_envelope_rule<T>(
        source: Option<Source>, field: RegenerationLeaseField<T>, result: Result<Option<T>, ()>,
    ) -> bool {
        let fallback = source == Some(Source::Fallback);
        &&& (!fallback || field is Empty) ==> result == Ok(None)
        &&& match field {
            RegenerationLeaseField::Document(document) => fallback ==> result == Ok(Some(document)),
            _ => true,
        }
        &&& (fallback && field is Malformed) ==> result is Err
    }

    pub open spec fn title_lease_namespace_rule(regenerating: bool, namespace: TitleLeaseNamespace) -> bool {
        match namespace {
            TitleLeaseNamespace::Ordinary { clear } => !regenerating && clear@ == "title_regeneration_lease"@,
            TitleLeaseNamespace::Regeneration { parent } => regenerating && parent@ == "title_regeneration_lease"@,
        }
    }

    pub open spec fn title_claim_millis_rule(elapsed: u128, signed: Option<i64>) -> bool {
        (elapsed > i64::MAX as u128 ==> signed.is_none())
            && (elapsed <= i64::MAX as u128 ==> signed.is_some() && signed.unwrap() as int == elapsed as int)
    }

    pub open spec fn initial_title_metadata_rule(
        title: Option<&str>, created_at: &str, result: InitialTitleMetadata<'_>,
    ) -> bool {
        result.title == title
            && (result.source.is_some() <==> title.is_some())
            && (result.source.is_some() ==> result.source.unwrap()@ == "user"@)
            && (result.set_at.is_some() <==> title.is_some())
            && (result.set_at.is_some() ==> result.set_at.unwrap()@ == created_at@)
    }

    pub open spec fn retained_title_fields_rule(fields: [&str; 20]) -> bool {
        &&& fields@[0]@ == "title"@
        &&& fields@[1]@ == "title_effect_floor"@
        &&& fields@[2]@ == "title_effect_custody"@
        &&& fields@[3]@ == "title_attempt_count"@
        &&& fields@[4]@ == "title_next_attempt_at"@
        &&& fields@[5]@ == "title_settled"@
        &&& fields@[6]@ == "title_regeneration_lease"@
        &&& fields@[7]@ == "title_source"@
        &&& fields@[8]@ == "title_set_at"@
        &&& fields@[9]@ == "title_attempted"@
        &&& fields@[10]@ == "title_lease_holder"@
        &&& fields@[11]@ == "title_lease_token"@
        &&& fields@[12]@ == "title_lease_mode"@
        &&& fields@[13]@ == "title_lease_acquired_at"@
        &&& fields@[14]@ == "title_lease_expires_at"@
        &&& fields@[15]@ == "title_commit_holder"@
        &&& fields@[16]@ == "title_commit_token"@
        &&& fields@[17]@ == "title_commit_mode"@
        &&& fields@[18]@ == "title_commit_acquired_at"@
        &&& fields@[19]@ == "title_commit_expires_at"@
    }

    pub open spec fn title_claim_identity_parts_rule(
        holder: &str, token: &str, mode: ClaimMode, acquired_ms: i64,
        expires_ms: i64, identity: ClaimIdentity,
    ) -> bool {
        &&& identity.holder@ == holder@
        &&& identity.token@ == token@
        &&& identity.mode == mode
        &&& identity.acquired_ms == acquired_ms
        &&& identity.expires_ms == expires_ms
    }

    pub open spec fn title_completed_claim_matches_rule(
        completed: Option<&ClaimIdentity>, requested: &ClaimIdentity, matches: bool,
    ) -> bool {
        matches <==> completed.is_some()
            && title_claim_identity_rule(completed.unwrap(), requested, true)
    }

    pub open spec fn title_claim_mode_name_rule(mode: ClaimMode, name: &str) -> bool {
        &&& (mode == ClaimMode::Generate) <==> (name@ == "generate"@)
        &&& (mode == ClaimMode::FallbackOnly) <==> (name@ == "fallback_only"@)
    }

    pub open spec fn title_attempt_recorded_rule(column: TitleOptionalColumn<bool>, result: Result<bool, ()>) -> bool {
        match column {
            TitleOptionalColumn::Absent => result == Ok::<bool, ()>(false),
            TitleOptionalColumn::Value(attempted) => result == Ok::<bool, ()>(attempted),
            TitleOptionalColumn::Malformed => result is Err,
        }
    }

    pub open spec fn title_optional_column_rule<T>(
        column: TitleOptionalColumn<T>, result: Result<Option<T>, ()>,
    ) -> bool {
        &&& (column is Absent) <==> (result == Ok(None))
        &&& (column is Malformed) <==> (result is Err)
        &&& (match column { TitleOptionalColumn::Value(value) => result == Ok(Some(value)), _ => true })
    }

    pub open spec fn title_claim_field_names_rule(completion: bool, fields: ClaimFields) -> bool {
        if completion {
            fields.holder@ == "title_commit_holder"@
                && fields.token@ == "title_commit_token"@
                && fields.mode@ == "title_commit_mode"@
                && fields.acquired_at@ == "title_commit_acquired_at"@
                && fields.expires_at@ == "title_commit_expires_at"@
        } else {
            fields.holder@ == "title_lease_holder"@
                && fields.token@ == "title_lease_token"@
                && fields.mode@ == "title_lease_mode"@
                && fields.acquired_at@ == "title_lease_acquired_at"@
                && fields.expires_at@ == "title_lease_expires_at"@
        }
    }

    pub open spec fn title_claim_field_order_rule(fields: ClaimFields, ordered: [&str; 5]) -> bool {
        ordered@ == seq![fields.holder, fields.token, fields.mode, fields.acquired_at, fields.expires_at]
    }

    pub open spec fn title_completion_metadata_rule(
        title: &str, source: Source, set_at: &str, token: &str,
        metadata: TitleCompletionMetadata,
    ) -> bool {
        &&& metadata.title_field@ == "title"@ && metadata.title@ == title@
        &&& metadata.source_field@ == "title_source"@
        &&& metadata.source@ == match source {
            Source::Fallback => "fallback"@,
            Source::Generated => "generated"@,
            Source::User => "user"@,
        }
        &&& metadata.set_at_field@ == "title_set_at"@ && metadata.set_at@ == set_at@
        &&& metadata.token_field@ == "title_commit_token"@ && metadata.token@ == token@
    }

    pub open spec fn title_claim_write_plan_rule(
        fields: ClaimFields, identity: ClaimIdentity, plan: [(&str, ClaimFieldValue); 5],
    ) -> bool {
        &&& plan@[0] == (fields.holder, ClaimFieldValue::Text(identity.holder))
        &&& plan@[1] == (fields.token, ClaimFieldValue::Text(identity.token))
        &&& plan@[2].0@ == fields.mode@
        &&& (match plan@[2].1 {
            ClaimFieldValue::Text(name) => title_claim_mode_name_rule(identity.mode, name),
            _ => false,
        })
        &&& plan@[3] == (fields.acquired_at, ClaimFieldValue::Millis(identity.acquired_ms))
        &&& plan@[4] == (fields.expires_at, ClaimFieldValue::Millis(identity.expires_ms))
    }

    pub open spec fn title_optional_text_rule(value: Option<&str>, column: TitleOptionalText) -> bool {
        match column {
            TitleOptionalText::Null => value.is_none(),
            TitleOptionalText::Text(text) => value.is_some() && text@ == value.unwrap()@,
        }
    }

    pub open spec fn title_effect_write_plan_rule(legacy_unresolved: bool, plan: TitleEffectWritePlan) -> bool {
        &&& plan.floor_field@ == "title_effect_floor"@
        &&& plan.custody_field@ == "title_effect_custody"@
        &&& plan.floor == if legacy_unresolved { 2i32 } else { 1i32 }
        &&& plan.marker.is_some() <==> legacy_unresolved
        &&& plan.marker.is_some() ==> {
            let marker = plan.marker.unwrap();
            &&& marker.version_field@ == "version"@ && marker.version == 1
            &&& marker.unresolved_field@ == "legacy_unresolved"@ && marker.unresolved
        }
    }

    pub open spec fn title_mutation_view_rule<I, T, C, S>(
        mutation: &TitleMutationData<I, T, C, S>, view: TitleMutationView<I, T, C, S>,
    ) -> bool {
        match mutation {
            TitleMutationData::Automatic { claim, title, source, set_at } => match view {
                TitleMutationView::Automatic {
                    claim: observed_claim, title: observed_title,
                    source: observed_source, set_at: observed_time,
                } => *observed_claim == *claim && *observed_title == *title
                    && *observed_source == *source && observed_time@ == set_at@,
                _ => false,
            },
            TitleMutationData::User { id, title, set_at, operation_token } => match view {
                TitleMutationView::User {
                    id: observed_id, title: observed_title,
                    set_at: observed_time, operation_token: observed_token,
                } => *observed_id == *id && *observed_title == *title
                    && observed_time@ == set_at@ && observed_token@ == operation_token@,
                _ => false,
            },
        }
    }

    pub open spec fn title_mutation_source_rule<I, T, C, S>(
        mutation: &TitleMutationData<I, T, C, S>, user: &S, selected: &S,
    ) -> bool {
        match mutation {
            TitleMutationData::Automatic { source, .. } => *selected == *source,
            TitleMutationData::User { .. } => *selected == *user,
        }
    }

    pub open spec fn title_mutation_success_rule<I, T, C, S, O>(
        mutation: &TitleMutationData<I, T, C, S>, set: O, outcome: TitleOutcomeData<O>,
    ) -> bool {
        outcome == match mutation {
            TitleMutationData::Automatic { .. } => TitleOutcomeData::Automatic(true),
            TitleMutationData::User { .. } => TitleOutcomeData::User(set),
        }
    }

    pub open spec fn title_settlement_outcome_rule<O>(
        settlement: Settlement, already: O, outcome: Option<TitleOutcomeData<O>>,
    ) -> bool {
        outcome == match settlement {
            Settlement::Proceed => None,
            Settlement::Automatic(completed) => Some(TitleOutcomeData::Automatic(completed)),
            Settlement::AlreadySet => Some(TitleOutcomeData::User(already)),
        }
    }
}

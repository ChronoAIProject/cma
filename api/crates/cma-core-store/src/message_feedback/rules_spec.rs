verus! {
    pub open spec fn feedback_expanded_rule(writer_allows: bool, previous: Option<bool>, expanded: bool) -> bool {
        expanded <==> writer_allows || previous == Some(true)
    }

    pub open spec fn feedback_write_plan_rule<V>(
        id: &str, schema: i64, previous: Option<FeedbackPredecessor<V>>, result: FeedbackWritePlan<V>,
    ) -> bool {
        match previous {
            None => result is Insert,
            Some(before) => {
                &&& (result is InvalidVersion) <==> before.version as int > i64::MAX as int
                &&& result is Replace <==> before.version as int <= i64::MAX as int
                &&& (result matches FeedbackWritePlan::Replace(plan) ==> {
                    &&& plan.id_field@ == "_id"@ && plan.id@ == id@
                    &&& plan.schema_field@ == "document_schema_version"@ && plan.schema == schema
                    &&& plan.version_field@ == "version"@
                    &&& plan.vote_field@ == "vote"@ && plan.vote == before.vote
                    &&& match plan.version {
                        VersionFence::LegacyOrMissing { alternatives, zero, exists, present } =>
                            before.version == 0 && alternatives@ == "$or"@ && zero == 0
                                && exists@ == "$exists"@ && !present,
                        VersionFence::Exact(revision) =>
                            0 < revision && revision as int == before.version as int,
                    }
                })
            },
        }
    }

    pub open spec fn feedback_write_matched_rule(matched: u64, applied: bool) -> bool {
        applied <==> matched == 1
    }

    pub open spec fn feedback_read_scope_rule(
        requested: FeedbackSubject, stored: Option<StoredFeedbackSubject>, schema: i64, result: FeedbackRead,
    ) -> bool {
        let witnessed = stored.is_some() && {
            let row = stored.unwrap();
            (row.key@, row.owner@, row.agent@, row.sequence as int, row.schema)
                == (requested.key@, requested.owner@, requested.agent@, requested.sequence as int, schema)
        };
        (result == FeedbackRead::Missing <==> stored.is_none())
            && (result == FeedbackRead::Accept <==> witnessed)
            && (result == FeedbackRead::Corrupt <==> stored.is_some() && !witnessed)
    }

    pub open spec fn feedback_list_query_rule(
        owner: &str, agent: &str, after: u64, through: u64, limit: u16, plan: FeedbackListQuery,
    ) -> bool {
        &&& plan.owner_field@ == "owner"@ && plan.owner@ == owner@
        &&& plan.agent_field@ == "agent_id"@ && plan.agent@ == agent@
        &&& plan.sequence_field@ == "sequence"@ && plan.sort == 1
        &&& plan.after_operator@ == "$gt"@ && plan.through_operator@ == "$lte"@
        &&& plan.after as int == if after > i64::MAX as u64 { i64::MAX as int } else { after as int }
        &&& plan.through as int == if through > i64::MAX as u64 { i64::MAX as int } else { through as int }
        &&& plan.vote_field@ == "vote"@ && plan.vote_operator@ == "$in"@
        &&& (plan.up@, plan.down@) == ("up"@, "down"@)
        &&& plan.limit as int == limit as int
    }

    pub open spec fn feedback_list_sequence_rule(
        owner: &str, agent: &str, schema: i64, row: &StoredFeedbackSubject, result: Option<u64>,
    ) -> bool {
        let matches = (row.owner@, row.agent@, row.schema) == (owner@, agent@, schema) && row.sequence > 0;
        match result {
            None => !matches,
            Some(sequence) => matches && sequence as int == row.sequence as int,
        }
    }

    pub open spec fn feedback_list_item_rule<V>(
        expected_key: &str, stored_key: &str, vote: Option<V>, result: Option<V>,
    ) -> bool {
        &&& expected_key@ == stored_key@ ==> result == vote
        &&& expected_key@ != stored_key@ ==> result.is_none()
    }

    pub open spec fn feedback_vote_attempt_rule(
        current: Option<StoredVote>, requested: Option<StoredVote>, result: FeedbackVoteAttempt,
    ) -> bool {
        (result == FeedbackVoteAttempt::Unchanged <==> current == requested)
            && (result == FeedbackVoteAttempt::ObserveAdmission <==> current != requested)
    }

    pub open spec fn feedback_vote_replacement_rule(
        requested: Option<StoredVote>, writer_allows: bool, previous_expanded: Option<bool>, allowed: bool,
    ) -> bool {
        allowed <==> writer_allows || (requested.is_some() && previous_expanded != Some(true))
    }

    pub open spec fn feedback_vote_retry_rule(completed: u8, next: Option<u8>) -> bool {
        (completed >= 32 ==> next.is_none())
            && (completed < 32 ==> next.is_some() && next.unwrap() as int == completed as int + 1)
    }

    pub open spec fn feedback_reason_attempt_rule(
        stored_version: u64, proposed_version: u64, result: FeedbackReasonAttempt,
    ) -> bool {
        result == FeedbackReasonAttempt::Replay <==> stored_version == proposed_version
    }

    pub open spec fn feedback_reason_admission_rule(writer_allows: bool, result: FeedbackReasonAdmission) -> bool {
        result == FeedbackReasonAdmission::Write <==> writer_allows
    }

    pub open spec fn feedback_reason_write_rule(applied: bool, result: FeedbackReasonWrite) -> bool {
        result == FeedbackReasonWrite::ReturnProposed <==> applied
    }

    pub open spec fn feedback_reason_readback_rule(
        stored_version: u64, proposed_version: u64, result: FeedbackReasonReadback,
    ) -> bool {
        result == FeedbackReasonReadback::ReturnStored <==> stored_version == proposed_version
    }

    pub open spec fn feedback_detail_fields_rule(fields: Seq<&str>) -> bool {
        &&& fields.len() == 5
        &&& fields[0]@ == "version"@
        &&& fields[1]@ == "reasons"@
        &&& fields[2]@ == "comment"@
        &&& fields[3]@ == "updated_at"@
        &&& fields[4]@ == "last_request"@
    }

    pub open spec fn feedback_detail_presence_rule(present: Seq<bool>, expanded: bool) -> bool {
        expanded <==> exists|index: int| 0 <= index < present.len() && #[trigger] present[index]
    }

    pub open spec fn feedback_legacy_encoding_rule(expanded: bool, fields: Option<[&str; 5]>) -> bool {
        (expanded <==> fields.is_none()) && (fields.is_some() ==> feedback_detail_fields_rule(fields.unwrap()@))
    }

    pub open spec fn feedback_identity_parts_rule<O, A>(
        owner: &O, agent: &A, sequence: u64, parts: (&O, &A, u64),
    ) -> bool {
        *parts.0 == *owner && *parts.1 == *agent && parts.2 == sequence
    }

    pub open spec fn stored_vote_rule(up: bool, vote: StoredVote) -> bool {
        match vote {
            StoredVote::Up => up,
            StoredVote::Down => !up,
        }
    }
}

verus! {
    pub open spec fn legacy_log_tail_query_rule(fields: &[(&str, PrefetchQueryValue)]) -> bool {
        legacy_log_tail_fields(fields, 2)
    }

    pub open spec fn legacy_log_tail_fields(fields: &[(&str, PrefetchQueryValue)], limit: i64) -> bool {
        use PrefetchQueryValue::{Array, Document, Int, Long, MaxKey, MinKey, Text};

        fields@ =~= seq![
            ("localField", Text("_id")),
            ("foreignField", Text("agent_id")),
            ("let", Document(&[("min_seq", Document(&[("$cond", Array(&[
                Document(&[("$or", Array(&[
                    Document(&[("$ne", Array(&[
                        Document(&[("$type", Text("$agent_log_format_v1"))]), Text("missing"),
                    ]))]),
                    Document(&[("$not", Array(&[Document(&[("$in", Array(&[
                        Document(&[("$type", Text("$agent_log_integrity_v1.head_seq"))]), Array(&[Text("int"), Text("long")]),
                    ]))])]))]),
                    Document(&[("$lt", Array(&[Text("$agent_log_integrity_v1.head_seq"), Long(0)]))]),
                ]))]),
                Document(&[("$literal", MaxKey)]),
                Document(&[("$cond", Array(&[
                    Document(&[("$gt", Array(&[Text("$agent_log_integrity_v1.head_seq"), Long(0)]))]),
                    Text("$agent_log_integrity_v1.head_seq"),
                    Document(&[("$literal", MinKey)]),
                ]))]),
            ]))]))])),
            ("pipeline", Array(&[
                Document(&[("$match", Document(&[("$expr", Document(&[("$gte",
                    Array(&[Text("$seq"), Text("$$min_seq")]),
                )]))]))]),
                Document(&[("$sort", Document(&[("seq", Int(1))]))]),
                Document(&[("$limit", Long(limit))]),
            ])),
            ("as", Text("legacy_log_tail")),
        ]
    }

    pub open spec fn budget_keys_query_rule(fields: &[(&str, PrefetchQueryValue)]) -> bool {
        budget_keys_fields(fields, "turn:")
    }

    pub open spec fn budget_keys_fields(fields: &[(&str, PrefetchQueryValue)], turn_prefix: &'static str) -> bool {
        use PrefetchQueryValue::{Array, Document, Text};

        fields@ =~= seq![("$concatArrays", Array(&[
            Document(&[("$map", Document(&[
                ("input", Document(&[("$filter", Document(&[
                    ("input", Text("$unfinished_commands")),
                    ("as", Text("cmd")),
                    ("cond", Document(&[("$eq", Array(&[
                        Document(&[("$type", Text("$$cmd._id"))]), Text("string"),
                    ]))])),
                ]))])),
                ("as", Text("cmd")),
                ("in", Document(&[("$concat", Array(&[Text("command:"), Text("$$cmd._id")]))])),
            ]))]),
            Document(&[("$map", Document(&[
                ("input", Document(&[("$filter", Document(&[
                    ("input", Text("$agents")),
                    ("as", Text("ag")),
                    ("cond", Document(&[("$and", Array(&[
                        Document(&[("$eq", Array(&[
                            Document(&[("$type", Text("$$ag._id"))]), Text("string"),
                        ]))]),
                        Document(&[("$in", Array(&[
                            Document(&[("$type", Text("$$ag.record.conversation.active_turn"))]),
                            Array(&[Text("int"), Text("long")]),
                        ]))]),
                    ]))])),
                ]))])),
                ("as", Text("ag")),
                ("in", Document(&[("$concat", Array(&[
                    Text(turn_prefix), Text("$$ag._id"), Text(":"),
                    Document(&[("$toString", Text("$$ag.record.conversation.active_turn"))]),
                ]))])),
            ]))]),
        ]))]
    }

    pub open spec fn prefetch_batch_field_rule(name: &str, field: BatchField) -> bool {
        (field == BatchField::Agents) == (name@ == "agents"@)
    }

    pub open spec fn prefetch_agent_field_rule(name: &str, field: AgentField) -> bool {
        (field == AgentField::LogTails) == (name@ == "legacy_log_tail"@)
    }

    pub open spec fn missing_evidence_text_rule(missing: MissingEvidence, text: &str) -> bool {
        text@ == (match missing {
            MissingEvidence::AgentId => "missing retirement prefetch agent _id"@,
            MissingEvidence::LogTails => "missing retirement prefetch legacy_log_tail"@,
            MissingEvidence::Agents => "missing retirement prefetch agents"@,
        })
    }

    pub open spec fn prefetch_agent_id_rule<I>(stored: PrefetchAgentId<I>, id: Option<I>) -> bool {
        match stored {
            PrefetchAgentId::String(expected) => id == Some(expected),
            PrefetchAgentId::Missing | PrefetchAgentId::WrongType => id is None,
        }
    }

    pub open spec fn prefetch_agent_evidence_rule<I, T>(
        id: Option<I>,
        tails: Option<T>,
        result: Result<(I, T), MissingEvidence>,
    ) -> bool {
        match result {
            Ok(found) => id == Some(found.0) && tails == Some(found.1),
            Err(missing) => (missing == MissingEvidence::AgentId && id is None)
                || (missing == MissingEvidence::LogTails && id is Some && tails is None),
        }
    }

    pub open spec fn prefetch_batch_evidence_rule<A>(
        agents: Option<A>,
        result: Result<A, MissingEvidence>,
    ) -> bool {
        match result {
            Ok(found) => agents == Some(found),
            Err(missing) => agents is None && missing == MissingEvidence::Agents,
        }
    }

    pub open spec fn migrated_debt_matches_rule(
        row: MigratedDebtRow<'_>, keys: [&str; 3], fence: i64, matches: bool,
    ) -> bool {
        let fence_matches = (row.fence matches MigratedDebtFence::Int32(value) && value as int == fence as int)
            || (row.fence matches MigratedDebtFence::Int64(value) && value == fence);
        let key_matches = row.key matches Some(key)
            && (key@ == keys@[0]@ || key@ == keys@[1]@ || key@ == keys@[2]@);
        let legacy = !row.op_id_present && !row.resource_id_present && !row.resource_kind_present;
        matches == (fence_matches && legacy && key_matches)
    }
}

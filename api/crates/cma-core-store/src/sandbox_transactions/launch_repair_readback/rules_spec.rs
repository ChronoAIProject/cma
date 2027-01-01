verus! {
    pub open spec fn launch_epoch_rule(
        field: LaunchEpochField, numbered: bool, result: Result<i64, LaunchEpochError>,
    ) -> bool {
        &&& ((result matches Err(LaunchEpochError::Invalid)) <==>
            (field is Malformed || (field is Absent && numbered)
                || (field matches LaunchEpochField::Integer(epoch) && epoch <= 0)))
        &&& ((result matches Err(LaunchEpochError::Exhausted)) <==>
            (field matches LaunchEpochField::Integer(epoch) && epoch == i64::MAX))
        &&& (result matches Ok(epoch) ==> (
            (field is Absent && epoch == 1) ||
            (field matches LaunchEpochField::Integer(previous) && epoch as int == previous as int + 1)
        ))
    }

    pub open spec fn same_launch_lineage(left: (&str, u64), right: (&str, u64)) -> bool {
        left.0@ == right.0@ && left.1 == right.1
    }

    pub open spec fn launch_lineage_rule(
        original: (&str, u64), retained: Option<(&str, u64)>,
        predecessor: Option<(&str, u64)>, result: LaunchLineage,
    ) -> bool {
        &&& ((result is Refused) <==>
            (retained matches Some(stored) && (predecessor is None || !same_launch_lineage(stored, original))))
        &&& ((result is Reconstruct) <==> (
            (retained matches Some(stored) && predecessor is Some && same_launch_lineage(stored, original))
            || (retained is None && (predecessor matches Some(prior) && same_launch_lineage(prior, original)))
        ))
    }

    pub open spec fn launch_workspace_pin_rule(
        saved: (u16, &str), expected_index: u16, current_id: &str, historical_id: &str, valid: bool,
    ) -> bool {
        valid <==> (saved.0 == expected_index && (saved.1@ == current_id@ || saved.1@ == historical_id@))
    }

    pub open spec fn launch_workspace_count_rule(
        stored: Option<usize>, requested: usize, valid: bool,
    ) -> bool {
        !valid <==> (stored matches Some(count) && count != requested)
    }

    pub open spec fn launch_workspace_action_rule(index: u16, action: LaunchWorkspaceAction) -> bool {
        &&& ((action is Default) <==> (index == 0))
        &&& (action matches LaunchWorkspaceAction::Profile(number) ==> number == index)
    }

    pub open spec fn launch_default_pin_rule<Row, Reference>(
        lineage: LaunchLineage, stored: Option<&Row>, first: Option<&Reference>,
        source: LaunchPinSource<'_, Row, Reference>,
    ) -> bool {
        &&& ((source is Stored) <==> (stored is Some && !(lineage is Refused)))
        &&& (source matches LaunchPinSource::Stored(pin) ==> stored == Some(pin))
        &&& ((source is Reconstruct) <==>
            (lineage is Reconstruct && stored is None && first is Some))
        &&& (source matches LaunchPinSource::Reconstruct(reference) ==> first == Some(reference))
    }

    pub open spec fn launch_repair_reservation_rule(
        saved_pin_matches: Option<bool>, same_keys: bool, reservation: LaunchReservation,
    ) -> bool {
        &&& ((reservation is Reserve) <==> (saved_pin_matches is None))
        &&& ((reservation is Refused) <==> (saved_pin_matches == Some(false)))
        &&& ((reservation is Retain) <==> (saved_pin_matches == Some(true) && same_keys))
    }

    pub open spec fn launch_key_source_rule<L>(predecessor: Option<L>, source: LaunchKeySource<L>) -> bool {
        match source {
            LaunchKeySource::Predecessor(lease) => predecessor == Some(lease),
            LaunchKeySource::Original => predecessor is None,
        }
    }

    #[verifier::prophetic]
    pub open spec fn launch_profile_admitted_rule<P, R, F: FnOnce(P, R) -> bool>(
        pinned: bool, profile: P, reference: R, valid: F, admitted: bool,
    ) -> bool {
        if admitted {
            pinned && valid.ensures((profile, reference), true)
        } else {
            !pinned || valid.ensures((profile, reference), false)
        }
    }

    pub open spec fn launch_reservation_free_rule<R>(occupied: Option<R>, free: bool) -> bool {
        free == (occupied is None)
    }

    pub open spec fn launch_reserved_ids_prefix<'a>(
        default: [&'a str; 3], items: Seq<LaunchReservedIds<'a>>, count: nat,
    ) -> Seq<&'a str>
        decreases count
    {
        if count == 0 {
            seq![default@[0], default@[1], default@[2]]
        } else {
            let item = items[count - 1];
            launch_reserved_ids_prefix(default, items, (count - 1) as nat) + seq![
                item.reserved, item.prior, item.prior_historical,
                item.original, item.original_historical,
            ]
        }
    }

    pub open spec fn launch_reserved_ids_rule<'a>(
        default: [&'a str; 3], items: Seq<LaunchReservedIds<'a>>, ids: Seq<&'a str>,
    ) -> bool {
        ids =~= launch_reserved_ids_prefix(default, items, items.len())
    }

    pub open spec fn launch_reserved_indices_rule(
        items: Seq<LaunchReservedIds<'_>>, indices: Seq<i32>,
    ) -> bool {
        &&& indices.len() == items.len() + 1
        &&& (forall |i: int| 0 <= i < items.len() ==> #[trigger] indices[i] == items[i].index as i32)
        &&& indices[items.len() as int] == 0
    }

    /// The profile of a pinned Workspace has one judgement.
    #[verifier::prophetic]
    pub open spec fn launch_profile_answers<P, R, F: FnOnce(P, R) -> bool>(pinned: bool, profile: P, reference: R, valid: F) -> bool {
        pinned ==> crate::rules::answers_one_result_for(valid, profile, reference)
    }
}

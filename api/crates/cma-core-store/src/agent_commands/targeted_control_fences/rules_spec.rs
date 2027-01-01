verus! {
    pub open spec fn targeted_floor_rule(text: Option<u64>, presentation: Option<u64>, result: Option<u64>) -> bool {
        match result {
            None => text.is_none() && presentation.is_none(),
            Some(floor) => (text == Some(floor) || presentation == Some(floor))
                && (text.is_none() || floor <= text.unwrap())
                && (presentation.is_none() || floor <= presentation.unwrap()),
        }
    }

    pub open spec fn targeted_output_fence_rule(
        mode: RevisionMode, text: Option<u64>, presentation: Option<u64>, observed: u64, current: u64,
        result: OutputFence,
    ) -> bool {
        &&& result.observed_advance == (observed < current
            && ((text.is_some() && text.unwrap() <= observed)
                || (presentation.is_some() && presentation.unwrap() <= observed)))
        &&& result.has_presentation == presentation.is_some()
        &&& match mode {
            RevisionMode::PublicCancel => targeted_floor_rule(text, presentation, result.fresh_floor),
            RevisionMode::PairedInterrupt => result.fresh_floor == presentation,
            RevisionMode::Exact => result.fresh_floor.is_none(),
        }
    }

    pub open spec fn targeted_response_fence_rule(field: ResponseFenceField, result: Option<u64>) -> bool {
        match field {
            ResponseFenceField::Absent => result == Some(1),
            ResponseFenceField::Invalid => result.is_none(),
            ResponseFenceField::Integer(value) => if 0 < value < i64::MAX {
                result.is_some() && result.unwrap() as int == value as int + 1
            } else {
                result.is_none()
            },
        }
    }

    pub open spec fn targeted_write_order_rule<Agent, Parent>(
        agent: Agent, parent: Parent, result: [ResourceFence<Agent, Parent>; 2],
    ) -> bool {
        result@[0] == ResourceFence::Agent(agent) && result@[1] == ResourceFence::Sandbox(parent)
    }
}

use cma_core_store::published_response_settlement::rules::*;
use vstd::prelude::*;

verus! {
    fn consequences(start: Option<u64>, source: Option<(bool, u64)>) {
        let decoded = followup::<u64, u64>(Evidence::TurnStart(Some(7u64)));
        assert(decoded == Followup::Read(7u64)); // checks response_followup_rule with published_response_settlement_client::consequences in published_response_settlement::reads_only_the_origin_and_settles_only_the_eligible_source
        let missing = followup::<u64, u64>(Evidence::TurnStart(None));
        assert(missing == Followup::None);
        let refused = followup::<u64, u64>(Evidence::Source(Some((false, 9u64))));
        assert(refused == Followup::None);
        let admitted = followup::<u64, u64>(Evidence::Source(Some((true, 9u64))));
        assert(admitted == Followup::Settle(9u64));
        if let Followup::Read(id) = followup::<u64, u64>(Evidence::TurnStart(start)) {
            assert(start == Some(id));
        }
        if let Followup::Settle(command) = followup::<u64, u64>(Evidence::Source(source)) {
            assert(source == Some((true, command)));
        }
    }
}

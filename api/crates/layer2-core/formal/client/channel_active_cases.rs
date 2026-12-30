use layer2_core::sandbox::channel_usage::{
    active_channel_id_absent, active_channel_timeline, ActiveChannelTimes,
};
use vstd::prelude::*;

verus! {

pub fn check_active_channel_id_absent(prior: &[&str], id: &str) {
    let actual = active_channel_id_absent(prior, id);
    let empty = active_channel_id_absent(&[], "first");
    let retained: &[&str] = &["first", "next"];
    let duplicate = active_channel_id_absent(retained, "next");
    let foreign = active_channel_id_absent(retained, "other");
    proof {
        assert(retained@ =~= seq!["first", "next"]);
        assert forall |i: int| 0 <= i < retained.len()
            implies (#[trigger] retained@[i])@ != "other"@ by {
            assert(i == 0 || i == 1);
        }
        assert(retained@[1]@ == "next"@);
    }
    assert((actual == (forall |i: int| 0 <= i < prior.len() ==> (#[trigger] prior@[i])@ != id@))
        && empty && foreign && !duplicate); // checks active_channel_id_absent_rule with check_active_channel_id_absent in sandbox::store::memory::agent_admission_tests::channel_usage::channel_state_checks_active_references_and_aggregate_bounds
}

pub fn check_active_channel_timeline(first: u64, last: u64) {
    let timeline = ActiveChannelTimes {
        creation: Some(1), attached: Some(2), changed: Some(9),
        first: Some(Some(first)), last: Some(Some(last)),
        aggregate_first: Some(3), aggregate_last: Some(8),
    };
    let actual = active_channel_timeline(timeline);
    let exact = active_channel_timeline(ActiveChannelTimes {
        creation: Some(9), attached: Some(9), changed: Some(9),
        first: Some(Some(9)), last: Some(Some(9)),
        aggregate_first: Some(9), aggregate_last: Some(9),
    });
    let unused = active_channel_timeline(ActiveChannelTimes {
        creation: Some(1), attached: Some(2), changed: Some(9),
        first: None, last: None, aggregate_first: None, aggregate_last: None,
    });
    let missing_aggregate = active_channel_timeline(ActiveChannelTimes {
        creation: Some(1), attached: Some(2), changed: Some(9),
        first: Some(Some(3)), last: Some(Some(7)),
        aggregate_first: Some(3), aggregate_last: None,
    });
    let late_attachment = active_channel_timeline(ActiveChannelTimes {
        creation: Some(1), attached: Some(10), changed: Some(9),
        first: None, last: None, aggregate_first: None, aggregate_last: None,
    });
    assert(actual == (3 <= first <= last <= 8)
        && exact && unused && !missing_aggregate && !late_attachment); // checks active_channel_timeline_rule with check_active_channel_timeline in sandbox::store::memory::agent_admission_tests::channel_usage::channel_state_checks_active_references_and_aggregate_bounds
}

}

use cma_core_store::retained_provider_readback::revive_forward_companions::{
    forward_revive_post_write, ForwardReviveCompanion,
};
use vstd::prelude::*;

verus! {

pub fn forward_post_write_keeps_exact_rows_and_write_order() {
    let tombstones = (3u8, 4u8);
    let retained: Option<u8> = Some(5u8);
    let quiet: Option<u8> = None;

    let legacy_present = vec![8u8, 6u8];
    let events_present = vec![2u8, 1u8, 4u8];
    let ghost legacy_present_rows = legacy_present@;
    let ghost event_present_rows = events_present@;
    let ghost legacy_present_value = legacy_present;
    let ghost event_present_value = events_present;
    proof {
        assert(retained == Some(5u8));
        assert(tombstones == (3u8, 4u8));
        assert(legacy_present_rows =~= seq![8u8, 6u8]);
        assert(event_present_rows =~= seq![2u8, 1u8, 4u8]);
        assert(legacy_present_value@ =~= legacy_present_rows);
        assert(event_present_value@ =~= event_present_rows);
    }
    let present =
        forward_revive_post_write(retained, legacy_present, tombstones, events_present);

    let legacy_absent = vec![8u8, 6u8];
    let events_absent = vec![2u8, 1u8, 4u8];
    let ghost legacy_absent_rows = legacy_absent@;
    let ghost event_absent_rows = events_absent@;
    let ghost legacy_absent_value = legacy_absent;
    let ghost event_absent_value = events_absent;
    proof {
        assert(quiet is None);
        assert(legacy_absent_rows =~= seq![8u8, 6u8]);
        assert(event_absent_rows =~= seq![2u8, 1u8, 4u8]);
        assert(legacy_absent_value@ =~= legacy_absent_rows);
        assert(event_absent_value@ =~= event_absent_rows);
    }
    let absent = forward_revive_post_write(quiet, legacy_absent, tombstones, events_absent);

    let ghost exact = legacy_present_rows =~= seq![8u8, 6u8]
        && event_present_rows =~= seq![2u8, 1u8, 4u8]
        && legacy_present_value@ =~= legacy_present_rows
        && event_present_value@ =~= event_present_rows
        && legacy_absent_rows =~= seq![8u8, 6u8]
        && event_absent_rows =~= seq![2u8, 1u8, 4u8]
        && legacy_absent_value@ =~= legacy_absent_rows
        && event_absent_value@ =~= event_absent_rows
        && present@ =~= seq![
            ForwardReviveCompanion::VerifyCredential(5u8),
            ForwardReviveCompanion::PublishLegacy(legacy_present_value),
            ForwardReviveCompanion::ClearTombstones(tombstones),
            ForwardReviveCompanion::SettleCommands,
            ForwardReviveCompanion::RecordUsage,
            ForwardReviveCompanion::AppendEvents(event_present_value),
        ]
        && absent@ =~= seq![
            ForwardReviveCompanion::PublishLegacy(legacy_absent_value),
            ForwardReviveCompanion::ClearTombstones(tombstones),
            ForwardReviveCompanion::SettleCommands,
            ForwardReviveCompanion::RecordUsage,
            ForwardReviveCompanion::AppendEvents(event_absent_value),
        ];
    assert(exact); // checks forward_revive_post_write_result with revive_forward_post_write_client::forward_post_write_keeps_exact_rows_and_write_order in boundary::revive_forward_companions::forward_companions_keep_exact_rows_and_write_order
}

}

#![cfg(feature = "reporting")]

use cma_usage::usage_store_rules::{usage_checkpoint_mode, UsageRecordMode};
use vstd::prelude::*;

verus! {

fn check_checkpoint_mode() {
    let capture = usage_checkpoint_mode(true, true);
    assert(capture is CaptureCheckpoint); // checks usage_checkpoint_mode_rule as usage_checkpoint_mode with check_checkpoint_mode in checkpoint_sweep::checkpoint_capture_precedes_funded
    let capture_only = usage_checkpoint_mode(true, false);
    let funded = usage_checkpoint_mode(false, true);
    let ordinary = usage_checkpoint_mode(false, false);
    assert(capture_only is CaptureCheckpoint && funded is FundedCheckpoint && ordinary is Checkpoint);
}

}

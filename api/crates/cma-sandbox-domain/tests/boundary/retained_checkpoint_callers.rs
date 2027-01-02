use cma_sandbox_domain::retained_checkpoint_callers::*;

#[test]
fn checkpoint_history_preserves_refusal_and_epoch() {
    let held = Some(3);
    assert_eq!(checked_checkpoint_history(None, None, "history"), Ok(()));
    assert_eq!(checked_checkpoint_history(None, Some((2, Ok(()))), "history"), Err("history"));
    assert_eq!(checked_checkpoint_history(held, Some((2, Err("previous"))), "history"), Err("previous"));
    assert_eq!(checked_checkpoint_history(held, Some((3, Ok(()))), "history"), Err("history"));
    assert_eq!(checked_checkpoint_history(held, Some((2, Ok(()))), "history"), Ok(()));
}

#[test]
fn checkpoint_manifest_keeps_the_actual_computed_outcome() {
    assert_eq!(checked_checkpoint_manifest(Ok("digest".into()), "digest", "manifest"), Ok(()));
    assert_eq!(checked_checkpoint_manifest(Ok("other".into()), "digest", "manifest"), Err("manifest"));
    assert_eq!(checked_checkpoint_manifest(Err("framing"), "digest", "manifest"), Err("framing"));
}

#[test]
fn background_checkpoint_preserves_authority_snapshot_and_upload() {
    for (generation, valid) in [(Some(3), true), (Some(0), false), (None, false)] {
        let record = BackgroundCheckpointFacts {
            home_sandbox: "sandbox",
            sandbox: "sandbox",
            epoch: 7,
            high_water: 7,
            capture: "capture",
            expected_capture: "capture",
            started_at: Some(1),
            ready_at: Some(2),
            next_fence: 1,
            lease: None,
            published: false,
            cancelled: false,
            generation,
        };
        assert_eq!(background_checkpoint_facts_valid(record), valid);
    }
    assert_eq!(checked_background_snapshot::<&str>(None), Ok(false));
    assert_eq!(checked_background_snapshot(Some((Err("invalid snapshot"), true))), Err("invalid snapshot"));
    assert_eq!(checked_background_snapshot(Some((Ok::<(), &str>(()), false))), Ok(false));
    assert_eq!(checked_background_snapshot(Some((Ok::<(), &str>(()), true))), Ok(true));
    for (ready, expected) in [(None, Err("job")), (Some(false), Err("job")), (Some(true), Ok(Some(19)))] {
        assert_eq!(checked_background_upload(Some(19), ready, "job"), expected);
    }
    assert_eq!(checked_background_upload(None::<u8>, None, "job"), Ok(None));
}

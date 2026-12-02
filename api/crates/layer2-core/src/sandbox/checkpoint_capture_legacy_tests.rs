use super::tests::active;
use super::*;
use crate::sandbox::lifecycle_test_support::retained_launch_home;
use serde_json::Value;

const BEFORE_EXPIRY: &str = "2026-09-05T00:34:59Z";
const EXPIRY: &str = "2026-09-05T00:35:00Z";
const RELEASED: &str = "2026-09-05T00:35:01Z";
const LEASE_UNTIL: &str = "2026-09-05T00:36:00Z";
const HOLDER: &str = "takeover";

#[test]
fn locked_base_capture_and_resume_rows_preserve_authority_through_release() {
    // Both rows use the predecessor's serialized authority, work and lease fields.
    let fixtures: [Value; 2] =
        serde_json::from_str(include_str!("checkpoint_capture_legacy_fixtures.json")).unwrap();
    for (mut fixture, (phase, writer_hold)) in fixtures.into_iter().zip([
        (
            SandboxCheckpointCapturePhase::Capture,
            "sandbox-lifecycle-v1:sbx_lifecycle:3",
        ),
        (
            SandboxCheckpointCapturePhase::ResumeWriters,
            "sandbox-lifecycle-v1:sbx_lifecycle:4:writer-hold:2",
        ),
    ]) {
        // Derive the original token with the locked-base algorithm from the synthetic hold.
        let token = format!("{:x}", Sha256::digest(writer_hold.as_bytes()));
        let legacy_authority = &mut fixture["lifecycle"]["checkpoint_capture"]["authority"];
        assert_eq!(legacy_authority["writer_resume_token"], "generated-by-test");
        legacy_authority["writer_resume_token"] = Value::String(token);
        let fixture: Value =
            serde_json::from_str(&serde_json::to_string(&fixture).unwrap()).unwrap();
        let original = &fixture["lifecycle"]["checkpoint_capture"];
        let capture: SandboxCheckpointCapture = serde_json::from_value(original.clone()).unwrap();
        let token = original["authority"]["writer_resume_token"]
            .as_str()
            .unwrap();
        let mut expected = original.clone();
        expected["work"].as_object_mut().unwrap().remove("step");
        assert_eq!(serde_json::to_value(&capture).unwrap(), expected);
        assert_eq!(capture.phase, phase);
        let fence = capture.work.lease.as_ref().unwrap().fence;

        let mut value = active();
        assert_eq!(fixture["id"].as_str(), Some(value.id.as_str()));
        value.lifecycle.next_authority = fixture["lifecycle"]["next_authority"].as_u64().unwrap();
        value.runtime = Some(capture.runtime.clone());
        value.lifecycle.home = Some(Box::new(retained_launch_home(&value.id)));
        value.lifecycle.checkpoint_capture = Some(capture.clone());
        value.validate().unwrap();
        assert!(!value.accepts_agent_and_workspace_admission());

        let mut forged = value.clone();
        forged
            .lifecycle
            .checkpoint_capture
            .as_mut()
            .unwrap()
            .authority
            .writer_resume_token = Some("a".repeat(64));
        assert!(forged.validate().is_err());

        let before = value.clone();
        assert!(value
            .claim_checkpoint_capture(HOLDER.into(), BEFORE_EXPIRY.into(), LEASE_UNTIL.into())
            .is_err());
        assert_eq!(value, before);
        value
            .claim_checkpoint_capture(HOLDER.into(), EXPIRY.into(), LEASE_UNTIL.into())
            .unwrap();

        let mut release_fence = fence + 1;
        let before = value.clone();
        assert!(value
            .complete_checkpoint_writer_resume("original-holder", fence, RELEASED.into())
            .is_err());
        assert_eq!(value, before);
        if phase == SandboxCheckpointCapturePhase::Capture {
            value
                .require_checkpoint_writer_resume(HOLDER, release_fence, RELEASED.into())
                .unwrap();
            value
                .claim_checkpoint_capture(HOLDER.into(), RELEASED.into(), LEASE_UNTIL.into())
                .unwrap();
            release_fence += 1;
        }
        let debt = value.lifecycle.checkpoint_capture.as_ref().unwrap();
        assert_eq!(debt.phase, SandboxCheckpointCapturePhase::ResumeWriters);
        assert_eq!(debt.authority, capture.authority);
        assert_eq!(debt.authority.writer_resume_token.as_deref(), Some(token));
        assert_eq!(debt.runtime, capture.runtime);
        assert_eq!(debt.checkpoint_epoch, capture.checkpoint_epoch);
        assert_eq!(debt.work.lease.as_ref().unwrap().fence, release_fence);

        value
            .complete_checkpoint_writer_resume(HOLDER, release_fence, RELEASED.into())
            .unwrap();
        assert!(value.lifecycle.checkpoint_capture.is_none());
        assert_eq!(
            value.lifecycle.checkpoint_capture_completed_at.as_deref(),
            Some(RELEASED)
        );
        assert!(value.accepts_agent_and_workspace_admission());
    }
}

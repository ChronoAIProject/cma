use super::*;
pub(crate) use cmaeg_media::media::video::test_fixtures::fixtures;

fn position(bytes: &[u8], kind: &[u8; 4]) -> usize {
    bytes.windows(4).position(|bytes| bytes == kind).unwrap() + 4
}

#[test]
fn gateway_video_wrappers_enforce_the_outbound_byte_limit() {
    let limit = crate::media::outbound::MAX_OUTBOUND_BYTES;
    let mut bytes = fixtures()[0].1.to_vec();
    let free = bytes.len();
    bytes.extend_from_slice(&((limit as usize - free) as u32).to_be_bytes());
    bytes.extend_from_slice(b"free");
    bytes.resize(limit as usize, 0);
    assert_eq!(inspect(&bytes), Some(Format::Mp4));
    assert!(silent_mp4(&bytes));

    bytes.push(0);
    let free_length = (bytes.len() - free) as u32;
    bytes[free..free + 4].copy_from_slice(&free_length.to_be_bytes());
    assert_eq!(
        cmaeg_media::media::video::inspect(&bytes, limit + 1),
        Some(Format::Mp4)
    );
    assert!(cmaeg_media::media::video::silent_mp4(&bytes, limit + 1));
    assert_eq!(inspect(&bytes), None);
    assert!(!silent_mp4(&bytes));
}

#[test]
fn native_whatsapp_video_refuses_other_codecs_and_misleading_profile_labels() {
    for bytes in [
        &include_bytes!("../../../tests/fixtures/media/h264_aac.mp4")[..],
        &include_bytes!("../../../tests/fixtures/media/hevc_4k.mp4")[..],
        &include_bytes!("../../../tests/fixtures/media/vp9_opus.webm")[..],
        &include_bytes!("../../../tests/fixtures/whatsapp-outbound/whatsapp-tone.m4a")[..],
    ] {
        assert!(inspect(bytes).is_none());
    }
    let mut high = include_bytes!("../../../tests/fixtures/media/h264_aac.mp4").to_vec();
    let avcc = position(&high, b"avcC");
    high[avcc + 1] = 66;
    high[avcc + 9] = 66; // SPS profile too; high-profile syntax is still refused.
    assert!(inspect(&high).is_none());
}

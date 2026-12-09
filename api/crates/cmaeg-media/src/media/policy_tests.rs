use super::{audio::AudioContainer, errors::FetchError, image_header::image_header};
use super::{image_policy::*, presentation::special, text::*};
use cmaeg_core::message::NativeMediaKind;

#[test]
fn stable_error_codes() {
    let errors = [
        (FetchError::NotRetrievable, "not_retrievable"),
        (FetchError::TooLarge, "too_large"),
        (FetchError::Unauthorized, "unauthorized"),
        (FetchError::NotFound, "not_found"),
        (FetchError::TimedOut, "timed_out"),
        (FetchError::Upstream, "upstream"),
        (FetchError::Rejected, "rejected"),
        (FetchError::Busy, "busy"),
        (FetchError::RateLimited, "rate_limited"),
    ];
    for (error, code) in errors {
        assert_eq!(error.as_str(), code);
        assert_eq!(error.to_string(), code);
    }
    let images = [
        (ImageError::UnsupportedFormat, "unsupported_format"),
        (ImageError::TooLargePixels, "too_large_pixels"),
        (ImageError::DecodeFailed, "decode_failed"),
        (ImageError::TooLarge, "too_large"),
        (ImageError::TimedOut, "timed_out"),
    ];
    for (error, code) in images {
        assert_eq!(error.as_str(), code);
        assert_eq!(error.to_string(), code);
    }
}

#[test]
fn audio_aliases_keep_the_upload_contract() {
    for (mimes, kind, format, upload) in [
        (
            &["audio/mpeg"][..],
            AudioContainer::Mp3,
            "mp3",
            "audio/mpeg",
        ),
        (&["video/mp4"][..], AudioContainer::Mp4, "mp4", "video/mp4"),
        (
            &["audio/m4a", "audio/mp4"][..],
            AudioContainer::M4a,
            "m4a",
            "audio/mp4",
        ),
        (
            &["audio/x-wav", "audio/wav"][..],
            AudioContainer::Wav,
            "wav",
            "audio/wav",
        ),
        (
            &["video/webm", "audio/webm"][..],
            AudioContainer::Webm,
            "webm",
            "audio/webm",
        ),
        (
            &["audio/ogg", "audio/opus"][..],
            AudioContainer::Ogg,
            "ogg",
            "audio/ogg",
        ),
        (
            &["audio/x-flac", "audio/flac"][..],
            AudioContainer::Flac,
            "flac",
            "audio/flac",
        ),
    ] {
        for mime in mimes {
            assert_eq!(AudioContainer::from_sniffed(mime), Some(kind));
        }
        assert_eq!(kind.format(), format);
        assert_eq!(kind.extension(), format);
        assert_eq!(kind.upload_mime(), upload);
    }
    for mime in [
        "audio/amr",
        "video/quicktime",
        "video/x-matroska",
        "AUDIO/OGG",
        "audio/ogg; codecs=opus",
    ] {
        assert_eq!(AudioContainer::from_sniffed(mime), None);
    }
}

#[test]
fn text_truncation_is_not_invalid_interior_utf8() {
    assert_eq!(decode(&[], false).unwrap().pages, vec![""]);
    assert_eq!(
        decode(&[0xef, 0xbb, 0xbf, b'x'], false).unwrap().pages,
        vec!["x"]
    );
    let prefix = &[b'a', 0xe2, 0x82];
    assert_eq!(decode(prefix, false), Err(TextError::NotText));
    assert_eq!(decode(prefix, true).unwrap().pages, vec!["a"]);
    for bytes in [&[b'a', 0xc3, b'b'][..], &[b'a', 0x80][..]] {
        assert_eq!(decode(bytes, true), Err(TextError::NotText));
    }
    assert_eq!(TextError::NotText.to_string(), "not_text");
}

#[test]
fn utf16_handles_endianness_odd_units_and_surrogates() {
    for bytes in [&[0xff, 0xfe, 0x41, 0][..], &[0xfe, 0xff, 0, 0x41][..]] {
        assert_eq!(decode(bytes, false).unwrap().pages, vec!["A"]);
    }
    assert_eq!(
        decode(&[0xff, 0xfe, 0x41, 0, 0x42], true).unwrap().pages,
        vec!["A"]
    );
    assert_eq!(
        decode(&[0xff, 0xfe, 0x41, 0, 0x42], false).unwrap().pages,
        vec!["A�"]
    );
    assert_eq!(
        decode(&[0xff, 0xfe, 0, 0xd8], true).unwrap().pages,
        vec![""]
    );
    assert_eq!(
        decode(&[0xff, 0xfe, 0, 0xd8], false).unwrap().pages,
        vec!["�"]
    );
}

#[test]
fn normalization_pages_excerpts_and_debug_preserve_the_contract() {
    assert_eq!(
        normalize("a\r\nb\rc\t\n\0\u{7f}\u{85}\u{202e}\u{2066}\u{200e}z"),
        "a\nb\nc\t\nz"
    );
    let text = format!("{}€", "a".repeat(PAGE_BYTES - 1));
    let doc = TextDocument::from_normalized(&text, false);
    assert_eq!(doc.pages.concat(), text);
    assert!(doc.pages.iter().all(|page| page.len() <= PAGE_BYTES));
    assert_eq!(doc.byte_len(), text.len() as u64);
    assert_eq!(
        excerpt(&doc, PAGE_BYTES),
        ("a".repeat(PAGE_BYTES - 1), true)
    );
    assert_eq!(excerpt(&doc, 0), (String::new(), true));
    let doc = TextDocument::from_normalized("secret-content", true);
    assert_eq!(excerpt(&doc, 100), ("secret-content".to_owned(), true));
    let shown = format!("{doc:?}");
    assert!(!shown.contains("secret-content"));
    assert!(shown.contains("bytes: 14"));
}

#[test]
fn image_bounds_and_header_eligibility_stay_exact() {
    assert_eq!(
        (MAX_PIXELS, MAX_SIDE, MAX_ALLOC),
        (18_000_000, 12_000, 128 * 1024 * 1024)
    );
    assert_eq!(DECODE_PEAK_BUDGET, 256 * 1024 * 1024);
    assert_eq!(DECODE_WALL_BUDGET.as_secs(), 3);
    assert_eq!((FULL.max_side, FULL.max_bytes), (2048, 1_048_576));
    assert_eq!((PREVIEW.max_side, PREVIEW.max_bytes), (768, 163_840));
    let mut png = vec![0u8; 26];
    png[8..16].copy_from_slice(b"\0\0\0\rIHDR");
    png[16..20].copy_from_slice(&6000u32.to_be_bytes());
    png[20..24].copy_from_slice(&3000u32.to_be_bytes());
    png[24] = 8;
    png[25] = 2;
    assert!(image_header(&png, "image/png"));
    for end in 0..26 {
        assert!(!image_header(&png[..end], "image/png"));
    }
    png[20..24].copy_from_slice(&3001u32.to_be_bytes());
    assert!(!image_header(&png, "image/png"));
    png[20..24].copy_from_slice(&3000u32.to_be_bytes());
    png[24] = 16;
    assert!(!image_header(&png, "image/png"));
    let mut jpeg = vec![0xff, 0xd8, 0xff, 0xc0, 0, 17, 8, 0, 1, 0, 1, 3];
    jpeg.extend_from_slice(&[0; 9]);
    assert!(image_header(&jpeg, "image/jpeg"));
    jpeg[3] = 0xc2;
    assert!(image_header(&jpeg, "image/jpeg"));
    jpeg[3] = 0xc1;
    assert!(!image_header(&jpeg, "image/jpeg"));
}

#[test]
fn native_kind_classification_has_no_issuance_authority() {
    for kind in [
        NativeMediaKind::Voice,
        NativeMediaKind::Animation,
        NativeMediaKind::Sticker,
    ] {
        assert!(special(kind));
    }
    for kind in [
        NativeMediaKind::Image,
        NativeMediaKind::File,
        NativeMediaKind::Audio,
        NativeMediaKind::Video,
    ] {
        assert!(!special(kind));
    }
}

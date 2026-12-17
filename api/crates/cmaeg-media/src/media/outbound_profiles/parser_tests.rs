use super::{bmff, ogg};

fn atom(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut bytes = ((body.len() + 8) as u32).to_be_bytes().to_vec();
    bytes.extend_from_slice(kind);
    bytes.extend_from_slice(body);
    bytes
}

#[test]
fn bmff_traversal_preserves_offsets_and_rejects_ambiguous_children() {
    let nested = atom(b"moov", &atom(b"mdat", &[1, 2, 3]));
    let top = bmff::atoms(&nested, 20).unwrap();
    let children = bmff::child(bmff::one(&top, b"moov").unwrap()).unwrap();
    let data = bmff::one(&children, b"mdat").unwrap();
    assert_eq!(data.body, &[1, 2, 3]);
    assert_eq!(data.body_offset, 36);
    for end in 1..nested.len() {
        assert!(bmff::atoms(&nested[..end], 0).is_none());
    }
    let duplicates = [atom(b"mdat", &[1]), atom(b"mdat", &[2])].concat();
    assert!(bmff::one(&bmff::atoms(&duplicates, 0).unwrap(), b"mdat").is_none());
    assert!(bmff::atoms(&nested, usize::MAX).is_none());
    assert!(bmff::u32_at(&nested, usize::MAX).is_none());
}

#[test]
fn bmff_extended_and_open_ended_sizes_remain_bounded() {
    let mut extended = 1u32.to_be_bytes().to_vec();
    extended.extend_from_slice(b"mdat");
    extended.extend_from_slice(&17u64.to_be_bytes());
    extended.push(42);
    let parsed = bmff::atoms(&extended, 0).unwrap();
    assert_eq!(parsed[0].body, &[42]);
    assert_eq!(parsed[0].body_offset, 16);
    extended[8..16].copy_from_slice(&u64::MAX.to_be_bytes());
    assert!(bmff::atoms(&extended, 0).is_none());
    let mut open = atom(b"mdat", &[42]);
    open[..4].fill(0);
    assert_eq!(bmff::atoms(&open, 0).unwrap()[0].body, &[42]);
    open[4..8].copy_from_slice(b"moov");
    assert!(bmff::atoms(&open, 0).is_none());
    assert!(bmff::atoms(&atom(b"free", &[]).repeat(257), 0).is_none());
}

#[test]
fn sample_ranges_require_complete_samples_inside_media_data() {
    let words = |values: &[u32]| {
        values
            .iter()
            .flat_map(|n| n.to_be_bytes())
            .collect::<Vec<_>>()
    };
    let sizes = words(&[0, 0, 2, 2, 3]);
    let mapping = words(&[0, 1, 1, 2, 1]);
    let top = [bmff::Atom {
        kind: *b"mdat",
        body: &[1, 2, 3, 4, 5],
        body_offset: 100,
    }];
    let ranges = |offset, limit| {
        let offsets = words(&[0, 1, offset]);
        let table = [
            bmff::Atom {
                kind: *b"stsz",
                body: &sizes,
                body_offset: 0,
            },
            bmff::Atom {
                kind: *b"stco",
                body: &offsets,
                body_offset: 0,
            },
            bmff::Atom {
                kind: *b"stsc",
                body: &mapping,
                body_offset: 0,
            },
        ];
        bmff::sample_ranges(&top, &table, limit)
    };
    assert_eq!(ranges(100, 2), Some(vec![100..102, 102..105]));
    assert!(ranges(100, 1).is_none());
    assert!(ranges(99, 2).is_none());
    assert!(ranges(101, 2).is_none());
}

#[test]
fn aac_sample_entry_requires_matching_codec_rate_and_channels() {
    let mut decoder = vec![0; 13];
    decoder[..2].copy_from_slice(&[0x40, 0x15]);
    decoder.extend_from_slice(&[5, 2, 0x11, 0x88]); // AAC-LC, 48 kHz, mono.
    let mut es = vec![0, 1, 0, 4, decoder.len() as u8];
    es.extend(decoder);
    let mut descriptor = vec![0, 0, 0, 0, 3, es.len() as u8];
    descriptor.extend(es);
    let mut body = vec![0; 28];
    body[6..8].copy_from_slice(&1u16.to_be_bytes());
    body[16..18].copy_from_slice(&1u16.to_be_bytes());
    body[18..20].copy_from_slice(&16u16.to_be_bytes());
    body[24..28].copy_from_slice(&(48_000u32 << 16).to_be_bytes());
    body.extend(atom(b"esds", &descriptor));
    let accepted = |body: &[u8]| {
        bmff::aac::sample_entry(&bmff::Atom {
            kind: *b"mp4a",
            body,
            body_offset: 0,
        })
        .is_some()
    };
    assert!(accepted(&body));
    body[17] = 2;
    assert!(!accepted(&body));
    body[17] = 1;
    body[24..28].copy_from_slice(&(44_100u32 << 16).to_be_bytes());
    assert!(!accepted(&body));
}

fn mono_ogg() -> Vec<u8> {
    let mut page = vec![0; 27];
    page[..4].copy_from_slice(b"OggS");
    page[5] = 6; // First and final page of one logical stream.
    page[26] = 3;
    page.extend_from_slice(&[19, 16, 1]);
    let mut head = [0; 19];
    head[..8].copy_from_slice(b"OpusHead");
    head[8..10].copy_from_slice(&[1, 1]);
    page.extend_from_slice(&head);
    page.extend_from_slice(b"OpusTags");
    page.extend_from_slice(&[0; 8]);
    page.push(0xf8);
    ogg::repair_checksums(&mut page);
    page
}

#[test]
fn ogg_requires_mono_opus_complete_pages_and_valid_checksums() {
    let page = mono_ogg();
    assert!(ogg::mono_opus(&page));
    for end in 0..page.len() {
        assert!(!ogg::mono_opus(&page[..end]));
    }
    assert!(!ogg::mono_opus(&page.repeat(2)));
    let mut changed = page.clone();
    *changed.last_mut().unwrap() ^= 1;
    assert!(!ogg::mono_opus(&changed));
    for (offset, value) in [(39, 2), (18, 1), (5, 2)] {
        let mut changed = page.clone();
        changed[offset] = value;
        ogg::repair_checksums(&mut changed);
        assert!(!ogg::mono_opus(&changed));
    }
}

use std::cell::Cell;

use cma_sandbox_adapter::read_archive_attributes as read;

#[test]
fn archive_attribute_names_preserve_list_order() {
    let listed = Cell::new(0);
    let reads = Cell::new(0);
    let path = c"/fixture";
    let captured = read(
        path,
        |received, destination| {
            assert_eq!(received, path);
            listed.set(listed.get() + 1);
            match destination {
                None => 5,
                Some(bytes) => {
                    bytes.copy_from_slice(b"z\0\0a\0");
                    5
                }
            }
        },
        |received, name, destination| {
            assert_eq!(received, path);
            let read_index = reads.get();
            reads.set(read_index + 1);
            match (read_index, name.to_bytes(), destination) {
                (0, b"z", None) | (2, b"a", None) => isize::from(read_index == 2),
                (1, b"z", Some(bytes)) => {
                    assert!(bytes.is_empty());
                    0
                }
                (3, b"a", Some(bytes)) => {
                    bytes.copy_from_slice(b"1");
                    1
                }
                _ => panic!("unexpected attribute read"),
            }
        },
    )
    .unwrap();
    assert_eq!(
        captured,
        [("YQ==".into(), "MQ==".into()), ("eg==".into(), "".into())]
    );
    assert_eq!(listed.get(), 2);
    assert_eq!(reads.get(), 4);
}

#[test]
fn attribute_reader_refuses_the_changed_second_value_length() {
    let observed = read(
        c"/fixture",
        |_, destination| {
            if let Some(bytes) = destination {
                bytes.copy_from_slice(b"a\0");
            }
            2
        },
        |_, _, destination| if destination.is_none() { 1 } else { 2 },
    );
    assert_eq!(
        observed,
        Err("archive source is unavailable, unsupported or changed")
    );
}

#[test]
fn archive_attribute_bounds_preserve_exact_observations() {
    const LIMIT: usize = 1_048_576;

    for (count, size, accepted) in [
        (127, 0, true),
        (128, 0, true),
        (1, LIMIT as isize, true),
        (2, LIMIT as isize / 2, true),
        (2, LIMIT as isize / 2 + 1, false),
        (129, 0, false),
        (1, LIMIT as isize + 1, false),
        (128, -1, false),
    ] {
        let names = b"a\0".repeat(count);
        let observed = read(
            c"/fixture",
            |_, destination| {
                if let Some(destination) = destination {
                    destination.copy_from_slice(&names);
                }
                names.len() as isize
            },
            |_, name, _| {
                assert_eq!(name, c"a");
                size
            },
        );
        assert_eq!(
            observed.is_ok(),
            accepted,
            "{count} names, {size} bytes each"
        );
    }
}

#[test]
fn archive_attribute_order_preserves_encoded_pairs() {
    let read_index = Cell::new(0);
    let attributes = read(
        c"/fixture",
        |_, destination| {
            if let Some(destination) = destination {
                destination.copy_from_slice(b"a\0\xff\0a\0");
            }
            6
        },
        |_, _, destination| {
            if let Some(destination) = destination {
                let index = read_index.get();
                destination[0] = [b'z', b'y', b'a'][index];
                read_index.set(index + 1);
            }
            1
        },
    )
    .unwrap();
    assert_eq!(
        attributes,
        [
            ("/w==".into(), "eQ==".into()),
            ("YQ==".into(), "YQ==".into()),
            ("YQ==".into(), "eg==".into()),
        ]
    );
}

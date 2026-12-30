use cma_types::{CoreError, DirectoryQuery, PageRequest};

#[test]
fn directory_counts_padding_in_the_byte_limit() {
    let invalid =
        CoreError::InvalidRequest("directory text must contain between 1 and 128 bytes".into());
    for (text, expected) in [
        (format!(" {} ", "é".repeat(63)), Ok(())),
        (format!(" {}", "é".repeat(64)), Err(invalid.clone())),
        (format!("{} ", "x".repeat(128)), Err(invalid.clone())),
        (" ".repeat(128), Err(invalid.clone())),
        ("\u{2003}\u{85}".into(), Err(invalid)),
    ] {
        let query = DirectoryQuery {
            page: PageRequest {
                limit: 1,
                cursor: None,
            },
            text: Some(text),
        };
        assert_eq!(query.validate(), expected);
    }
}

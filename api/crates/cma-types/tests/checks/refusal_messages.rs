use cma_types::{ActivityQuery, CoreError, DirectoryQuery, PageRequest};

fn assert_invalid_request(error: CoreError, message: &str) {
    assert_eq!(error, CoreError::InvalidRequest(message.into()));
    assert_eq!(error.code(), "invalid_request");
    assert_eq!(error.to_string(), format!("invalid request: {message}"));
}

#[test]
fn paging_refusal_messages_cross_both_public_paths() {
    for (limit, cursor, message) in [
        (0, Some(""), "page limit must be between 1 and 200"),
        (201, None, "page limit must be between 1 and 200"),
        (1, Some(""), "page cursor must not be empty"),
        (200, Some(""), "page cursor must not be empty"),
    ] {
        let page = PageRequest {
            limit,
            cursor: cursor.map(str::to_owned),
        };
        assert_invalid_request(
            PageRequest::new(limit, page.cursor.clone()).unwrap_err(),
            message,
        );
        let directory = DirectoryQuery {
            page,
            text: Some(" ".into()),
        };
        assert_invalid_request(directory.validate().unwrap_err(), message);
    }

    let cursor = " opaque cursor ";
    let page = PageRequest::new(200, Some(cursor.into())).unwrap();
    assert_eq!((page.limit, page.cursor.as_deref()), (200, Some(cursor)));
    let directory = DirectoryQuery {
        page,
        text: Some(" ".into()),
    };
    assert_invalid_request(
        directory.validate().unwrap_err(),
        "directory text must contain between 1 and 128 bytes",
    );
}

#[test]
fn activity_time_refusal_messages_cross_both_public_paths() {
    let start = "1970-01-01T00:00:00Z";
    for (from, before, message) in [
        ("invalid", start, "activity time must be RFC 3339"),
        (start, "invalid", "activity time must be RFC 3339"),
        (
            start,
            "1970-01-01T01:00:00+01:00",
            "activity start must precede its end",
        ),
        (
            "1970-01-01T00:00:00.0000000002Z",
            "1970-01-01T00:00:00.0000000001Z",
            "activity start must precede its end",
        ),
    ] {
        let mut query = ActivityQuery {
            recorded_from: Some(from.into()),
            recorded_before: Some(before.into()),
            ..ActivityQuery::default()
        };
        assert_invalid_request(query.validate().unwrap_err(), message);
        assert_invalid_request(query.recorded_bounds_ms().unwrap_err(), message);
        query.limit = 201;
        assert_invalid_request(
            query.validate().unwrap_err(),
            "activity limit must be between 1 and 200",
        );
        assert_invalid_request(query.recorded_bounds_ms().unwrap_err(), message);
    }

    let query = ActivityQuery {
        recorded_from: Some(start.into()),
        recorded_before: Some("1970-01-01T00:00:00.0000000001Z".into()),
        ..ActivityQuery::default()
    };
    assert_eq!(query.validate(), Ok(()));
    assert_eq!(query.recorded_bounds_ms(), Ok((Some(0), Some(1))));
}

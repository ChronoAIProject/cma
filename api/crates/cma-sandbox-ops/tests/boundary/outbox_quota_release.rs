use std::{collections::VecDeque, sync::Mutex};

use cma_sandbox_ops::outbox_quota_release::*;
use mongodb::bson::{doc, Bson, Document};

type Error = &'static str;

struct Recorder {
    rows: VecDeque<Document>,
    owner_fence: i64,
    current: QuotaFence,
    matches: u64,
    events: Mutex<Vec<&'static str>>,
}

impl Recorder {
    fn event(&self, event: &'static str) {
        self.events.lock().unwrap().push(event);
    }
}

impl QuotaReleaseFields for Recorder {
    type Error = Error;

    fn invalid(reason: &'static str) -> Error {
        reason
    }

    fn integer(row: &Document, field: &str) -> Result<i64, Error> {
        match row.get(field) {
            Some(Bson::Int32(value)) => Ok(i64::from(*value)),
            Some(Bson::Int64(value)) => Ok(*value),
            _ => Err("stored integer"),
        }
    }

    fn text<'a>(row: &'a Document, field: &str) -> Result<&'a str, Error> {
        let text = row.get_str(field).map_err(|_| "stored string")?;
        Self::checked_text(text)?;
        Ok(text)
    }

    fn checked_text(text: &str) -> Result<(), Error> {
        if text.trim().is_empty() || text.chars().any(char::is_control) {
            Err("empty or malformed identity")
        } else {
            Ok(())
        }
    }

    fn optional_document<'a>(
        row: &'a Document,
        field: &str,
    ) -> Result<Option<&'a Document>, Error> {
        row.get(field)
            .map(|item| item.as_document().ok_or("stored document"))
            .transpose()
    }

    fn fence(row: &Document) -> Result<u64, Error> {
        u64::try_from(Self::integer(row, "op_fence")?).map_err(|_| "stored origin fence")
    }

    fn signed(value: u64) -> Result<i64, Error> {
        i64::try_from(value).map_err(|_| "BSON integer range")
    }
}

#[async_trait::async_trait]
impl QuotaReleasePort for Recorder {
    type Transaction = u8;
    type Rows = VecDeque<Document>;

    fn released_filter(&self, owner: &str) -> Document {
        self.event("filter");
        doc! {"owner":owner}
    }

    async fn owner_fence(&self, tx: &mut u8, owner: &str) -> Result<i64, Error> {
        assert_eq!(*tx, 7);
        assert_eq!(owner, "owner");
        self.event("owner");
        Ok(self.owner_fence)
    }

    async fn scan(&self, tx: &mut u8, filter: &Document) -> Result<Self::Rows, Error> {
        assert_eq!(*tx, 7);
        assert_eq!(filter, &doc! {"owner":"owner"});
        self.event("scan");
        Ok(self.rows.clone())
    }

    async fn next(&self, tx: &mut u8, rows: &mut Self::Rows) -> Result<Option<Document>, Error> {
        assert_eq!(*tx, 7);
        self.event("next");
        Ok(rows.pop_front())
    }

    async fn check_fence(&self, tx: &mut u8, id: &str, fence: u64) -> Result<QuotaFence, Error> {
        assert_eq!(*tx, 7);
        assert_eq!((id, fence), ("native", 9));
        self.event("fence");
        Ok(self.current)
    }

    async fn acknowledge(
        &self,
        tx: &mut u8,
        filter: &Document,
        row: &Document,
        id: &str,
        release: QuotaReleaseOrigin<'_>,
    ) -> Result<u64, Error> {
        assert_eq!(*tx, 7);
        assert_eq!(filter, &doc! {"owner":"owner"});
        assert_eq!(row.get_str("_id").unwrap(), id);
        if id == "native" {
            assert_eq!(
                release,
                QuotaReleaseOrigin {
                    operation: Some("retire"),
                    fence: 7
                }
            );
        } else {
            assert_eq!(id, "historical");
            assert_eq!(
                release,
                QuotaReleaseOrigin {
                    operation: None,
                    fence: 8
                }
            );
        }
        self.event("write");
        Ok(self.matches)
    }

    fn superseded(&self) -> Error {
        "superseded"
    }
    fn stale_fence(&self) -> Error {
        "stale"
    }
}

fn native() -> Document {
    doc! {
        "_id":"native", "owner_slot_released": true,
        "op_lease": {"op_id":"retire", "op_fence":9_i64, "admitted_fence":7_i64},
        "owner_slot_release_origin": {"op_id":"retire", "op_fence":7_i32},
        "quota_release_acknowledgement": {"op_id":"retire", "origin_fence":7_i64}
    }
}

fn historical() -> Document {
    doc! {
        "_id":"historical", "owner_slot_released":true, "status":"failed",
        "record":{"work":{"next_fence":9_i64}},
        "quota_release_acknowledgement":{"op_id":null,"origin_fence":8_i64}
    }
}

#[test]
fn quota_acknowledgement_preserves_bson_error_order() {
    let check = verify_quota_release::<Recorder>;
    assert_eq!(check(&native()), Ok(true));
    assert_eq!(check(&historical()), Ok(true));
    assert_eq!(
        check(&doc! {"owner_slot_released":[true], "op_lease":false}),
        Err("owner slot release flag")
    );
    assert_eq!(
        check(&doc! {"owner_slot_released":false, "quota_release_acknowledgement":0}),
        Ok(false)
    );
    assert_eq!(
        check(&doc! {"owner_slot_released":true, "op_lease":false}),
        Ok(false)
    );

    let mut row = historical();
    row.insert(
        "quota_release_acknowledgement",
        doc! {"origin_fence":"malformed"},
    );
    assert_eq!(check(&row), Ok(false));

    row.insert(
        "quota_release_acknowledgement",
        doc! {"origin_fence":"malformed","op_id":null},
    );
    assert_eq!(check(&row), Err("stored integer"));
    row.insert(
        "quota_release_acknowledgement",
        doc! {"origin_fence":7_i64,"op_id":null},
    );
    assert_eq!(check(&row), Ok(false));
    row.insert(
        "quota_release_acknowledgement",
        doc! {"origin_fence":8_i64,"op_id":"not history"},
    );
    assert_eq!(check(&row), Ok(false));
}

#[test]
fn quota_origin_preserves_native_and_historical_lineage() {
    let original = original_quota_release::<Recorder>;
    let mut row = native();
    let held_lease = row.get_document("op_lease").unwrap().clone();
    let verify = |row: &Document| {
        original_quota_release::<Recorder>(row, Some(&held_lease)).map(|origin| origin.fence)
    };
    assert_eq!(verify(&row), Ok(7));
    let missing = doc! {"op_fence":7_i64, "other":null};
    row.insert("owner_slot_release_origin", missing);
    assert_eq!(verify(&row), Err("slot release operation"));
    row.insert(
        "owner_slot_release_origin",
        doc! {"op_id":"foreign", "op_fence":7_i64},
    );
    assert_eq!(verify(&row), Err("slot release lineage"));
    row.insert(
        "owner_slot_release_origin",
        doc! {"op_id":"foreign", "op_fence":6_i64},
    );
    assert_eq!(verify(&row), Ok(6));
    row.insert(
        "owner_slot_release_origin",
        doc! {"op_id":"retire", "op_fence":0_i64},
    );
    assert_eq!(verify(&row), Err("slot release fence"));
    assert_eq!(original(&historical(), None).unwrap().fence, 8);
    assert_eq!(
        original(&historical(), Some(&held_lease)),
        Err("missing original slot release")
    );
    let invalid = doc! {"status":"failed", "record":{"work":{"next_fence":1_i64}}};
    assert_eq!(original(&invalid, None), Err("historical release fence"));
    let mut historical = historical();
    historical.insert(
        "owner_slot_release_origin",
        doc! {"op_id":null, "op_fence":7_i64},
    );
    assert_eq!(
        original(&historical, None),
        Err("historical slot release lineage")
    );
}

#[tokio::test]
async fn quota_offset_keeps_original_session_and_cas_order() {
    let run = |owner_fence, current, matches| async move {
        let port = Recorder {
            rows: VecDeque::from([native(), historical()]),
            owner_fence,
            current,
            matches,
            events: Mutex::default(),
        };
        let mut tx = 7;
        let pending = acknowledge_quota_release(&port, &mut tx, "owner");
        fn assert_send(_: &impl Send) {}
        assert_send(&pending);
        let result = pending.await;
        (result, port.events.into_inner().unwrap())
    };
    let order = [
        "owner", "filter", "scan", "next", "fence", "write", "next", "write", "next",
    ];
    let (result, events) = run(0, QuotaFence::Current, 1).await;
    assert_eq!(result, Ok(2));
    assert_eq!(events, order);
    let (result, events) = run(-1, QuotaFence::Current, 1).await;
    assert_eq!(result, Err("owner admission fence"));
    assert_eq!(events, &order[..1]);
    let (result, events) = run(1, QuotaFence::Stale, 1).await;
    assert_eq!(result, Err("stale"));
    assert_eq!(events, &order[..5]);
    for count in [0, 2] {
        let (result, events) = run(1, QuotaFence::Current, count).await;
        assert_eq!(result, Err("superseded"));
        assert_eq!(events, &order[..6]);
    }
}

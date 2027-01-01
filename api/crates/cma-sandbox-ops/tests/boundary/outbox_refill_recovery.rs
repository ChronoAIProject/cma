use std::sync::Mutex;

use cma_sandbox_ops::{
    outbox_refill_recovery::{recover_refills, RefillCandidate, RefillRecoveryPort},
    outbox_refill_rules::*,
};
use futures_util::stream;

const EXPIRED: &str = "00000000-0000-0000-0000-000000000001";
const LIVE: &str = "00000000-0000-0000-0000-000000000002";
const UNKNOWN: &str = "00000000-0000-0000-0000-000000000003";

#[test]
fn refill_scope_and_budget_keep_exact_edges() {
    assert!(!refill_scope(&[], 1));
    assert!(!refill_scope(&[3], 0));
    assert!(refill_scope(&[3], 1));
    assert!(!refill_departure(None));
    assert!(!refill_departure(Some(false)));
    assert!(refill_departure(Some(true)));
    assert_eq!(refill_after_activation(0), None);
    assert_eq!(refill_after_activation(1), None);
    assert_eq!(refill_after_activation(2), Some(1));
    assert_eq!(refill_after_activation(u16::MAX), Some(u16::MAX - 1));
}

#[test]
fn refill_creator_accepts_only_the_original_uuid_spelling() {
    assert!(refill_creator_uuid("00000000-0000-0000-0000-000000000000"));
    assert!(refill_creator_uuid("ffffffff-ffff-ffff-ffff-ffffffffffff"));
    assert!(!refill_creator_uuid("ffffffff-ffff-ffff-ffff-fffffffffffg"));
    assert!(!refill_creator_uuid("FFFFFFFF-FFFF-FFFF-FFFF-FFFFFFFFFFFF"));
    assert!(!refill_creator_uuid("ffffffffffffffffffffffffffffffff"));
    assert!(!refill_creator_uuid(
        "{ffffffff-ffff-ffff-ffff-ffffffffffff}"
    ));
    assert!(!refill_creator_uuid(
        "urn:uuid:ffffffff-ffff-ffff-ffff-ffffffffffff"
    ));
    assert!(!refill_creator_uuid("ffffffff_ffff-ffff-ffff-ffffffffffff"));
    assert!(!refill_creator_uuid("ffffffff-ffff-ffff-ffff-ffffffffffé"));
    for candidate in [
        EXPIRED,
        LIVE,
        UNKNOWN,
        "FFFFFFFF-FFFF-FFFF-FFFF-FFFFFFFFFFFF",
        "00000000-0000-0000-0000-000000000000",
    ] {
        let previous =
            uuid::Uuid::try_parse(candidate).is_ok_and(|uuid| uuid.to_string() == candidate);
        assert_eq!(refill_creator_uuid(candidate), previous);
    }
}

#[test]
fn refill_pool_claim_keeps_its_original_origin_and_payload() {
    let claim = RefillPayload::PoolClaim {
        prepared: false,
        claim_key: "stored".into(),
    };
    assert_eq!(
        refill_claim_source(Some(7), claim),
        Some((7, false, "stored".into()))
    );
    assert_eq!(refill_claim_source(Some(7), RefillPayload::Other), None);
    assert_eq!(refill_claim_source(None::<i32>, RefillPayload::Other), None);
    assert!(!refill_prepared_creator(None, true));
    assert!(!refill_prepared_creator(Some(EXPIRED), false));
    assert!(refill_prepared_creator(Some(""), true));
}

#[derive(Clone)]
struct Row {
    debt: &'static str,
    bucket: u16,
    key: &'static str,
    prepared: bool,
}

struct Recorder {
    rows: Vec<Result<Row, &'static str>>,
    fail_write: bool,
    events: Mutex<Vec<String>>,
}

impl Recorder {
    fn record(&self, event: impl Into<String>) {
        self.events.lock().unwrap().push(event.into());
    }
}

#[async_trait::async_trait]
impl RefillRecoveryPort for Recorder {
    type Error = &'static str;
    type Filter = u8;
    type Registry = u8;
    type Row = Row;
    type Rows = stream::Iter<std::vec::IntoIter<Result<Row, &'static str>>>;
    type Origin = &'static str;

    fn filter(&self, buckets: &[u16], local_member: &str) -> Result<u8, Self::Error> {
        assert_eq!(buckets, [3, 8]);
        assert_eq!(local_member, "member");
        self.record("filter");
        Ok(11)
    }

    async fn creators(&self, filter: &u8) -> Result<Vec<Option<String>>, Self::Error> {
        assert_eq!(*filter, 11);
        self.record("creators");
        Ok(vec![
            None,
            Some("abcd".into()),
            Some(EXPIRED.into()),
            Some(LIVE.into()),
            Some(UNKNOWN.into()),
        ])
    }

    fn registry(&self) -> Result<u8, Self::Error> {
        self.record("registry");
        Ok(13)
    }

    async fn expiry_confirmed(&self, registry: &u8, creator: &str) -> Option<bool> {
        assert_eq!(*registry, 13);
        match creator {
            EXPIRED => {
                self.record("expired");
                Some(true)
            }
            LIVE => {
                self.record("live");
                Some(false)
            }
            UNKNOWN => {
                self.record("unknown");
                None
            }
            _ => panic!("unqualified creator reached membership: {creator}"),
        }
    }

    async fn rows(
        &self,
        filter: u8,
        departed: Vec<String>,
        limit: u16,
    ) -> Result<Self::Rows, Self::Error> {
        assert_eq!(filter, 11);
        assert_eq!(departed, [EXPIRED]);
        assert_eq!(limit, 2);
        self.record("rows");
        Ok(stream::iter(self.rows.clone()))
    }

    fn candidate(&self, row: &Row) -> Result<RefillCandidate<&'static str>, Self::Error> {
        self.record(row.debt);
        if row.debt == "invalid" {
            return Err("candidate");
        }
        Ok(RefillCandidate {
            debt_key: row.debt.into(),
            shard: row.bucket,
            origin: Some("issued"),
            payload: RefillPayload::PoolClaim {
                prepared: row.prepared,
                claim_key: row.key.into(),
            },
        })
    }

    fn creator<'a>(&self, _: &'a Row) -> Option<&'a str> {
        Some(EXPIRED)
    }

    fn claim_key(&self, origin: &&str) -> String {
        assert_eq!(*origin, "issued");
        self.record("derive");
        "claim".into()
    }

    async fn activate(&self, debt_key: &str, now_ms: i64) -> Result<(), Self::Error> {
        assert_eq!(now_ms, 23);
        self.record(format!("write {debt_key}"));
        if self.fail_write {
            Err("write failed")
        } else {
            Ok(())
        }
    }
}

#[tokio::test]
async fn refill_activation_preserves_current_shard_and_write_cap() {
    let row = |debt, bucket, key, prepared| {
        Ok(Row {
            debt,
            bucket,
            key,
            prepared,
        })
    };
    let port = Recorder {
        rows: vec![
            row("invalid", 3, "claim", true),
            row("unprepared", 3, "claim", false),
            row("wrong key", 3, "foreign", true),
            row("foreign shard", 8, "claim", true),
            row("first", 3, "claim", true),
            row("second", 3, "claim", true),
            Err("unread cursor error"),
        ],
        fail_write: false,
        events: Mutex::default(),
    };
    let current = |bucket| {
        port.record(format!("current {bucket}"));
        bucket == 3
    };
    let pass = recover_refills(&port, &[3, 8], "member", current, 2, 23);
    fn assert_send(_: &impl Send) {}
    assert_send(&pass);
    pass.await.unwrap();
    assert_eq!(
        port.events.into_inner().unwrap(),
        [
            "filter",
            "creators",
            "registry",
            "expired",
            "live",
            "unknown",
            "rows",
            "invalid",
            "unprepared",
            "wrong key",
            "derive",
            "foreign shard",
            "derive",
            "current 8",
            "first",
            "derive",
            "current 3",
            "write first",
            "second",
            "derive",
            "current 3",
            "write second",
        ]
    );

    for (rows, fail_write, expected) in [
        (
            vec![
                Ok(Row {
                    debt: "first",
                    bucket: 3,
                    key: "claim",
                    prepared: true,
                }),
                Err("unread"),
            ],
            true,
            "write failed",
        ),
        (vec![Err("cursor failed")], false, "cursor failed"),
    ] {
        let port = Recorder {
            rows,
            fail_write,
            events: Mutex::default(),
        };
        assert_eq!(
            recover_refills(&port, &[3, 8], "member", |bucket| bucket == 3, 2, 23).await,
            Err(expected)
        );
    }
}

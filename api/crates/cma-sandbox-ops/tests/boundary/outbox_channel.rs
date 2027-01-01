use std::{collections::VecDeque, future::ready, sync::Mutex};

use cma_sandbox_ops::outbox_channel::{
    channel_finish, channel_prepare, channel_requalified, channel_requalifying, deliver_channel,
    ChannelAttempt::{Original, Requalification},
    ChannelFault::{CustodyLost, Permanent, ProofUnavailable, Unavailable, VersionConflict},
    ChannelPreparation,
};
use cma_sandbox_ops::{
    outbox_channel::{ChannelAttempt, ChannelFault},
    outbox_channel_delivery::{deliver_channels, ChannelDeliveryPort},
};

#[tokio::test]
async fn requalifies_only_after_version_conflict() {
    for (responses, expected, calls) in [
        (
            vec![Ok::<_, ChannelFault<()>>("evidence")],
            Ok("evidence"),
            vec![Original],
        ),
        (
            vec![Err(VersionConflict), Ok("replacement")],
            Ok("replacement"),
            vec![Original, Requalification],
        ),
        (
            vec![Err(VersionConflict), Err(VersionConflict)],
            Err(VersionConflict),
            vec![Original, Requalification],
        ),
        (vec![Err(Unavailable)], Err(Unavailable), vec![Original]),
    ] {
        let mut observed = Vec::new();
        let mut responses = responses.into_iter();
        let result = deliver_channel(|attempt| {
            observed.push(attempt);
            ready(responses.next().unwrap())
        })
        .await;
        assert_eq!(result, expected);
        assert_eq!(observed, calls);
    }
}

#[test]
fn channel_routes_preserve_exact_inputs() {
    assert!(matches!(
        channel_prepare(None::<u8>, None::<u8>),
        ChannelPreparation::MissingProof
    ));
    assert!(matches!(
        channel_prepare(Some(7u8), None::<u8>),
        ChannelPreparation::Unavailable
    ));
    assert!(matches!(
        channel_prepare(Some(7u8), Some(9u8)),
        ChannelPreparation::Ready { key: 7, port: 9 }
    ));
    assert!(!channel_requalifying(Original));
    assert!(channel_requalifying(Requalification));
    assert_eq!(channel_requalified(Original, Some("replacement")), None);
    assert_eq!(
        channel_requalified(Requalification, Some("replacement")),
        Some("replacement")
    );
    assert_eq!(channel_requalified::<u8>(Requalification, None), None);
    assert_eq!(
        channel_finish(Err::<u8, ChannelFault<u8>>(VersionConflict)),
        Err(ProofUnavailable)
    );
    assert_eq!(
        channel_finish(Err::<u8, _>(Permanent(3))),
        Err(Permanent(3))
    );
    assert_eq!(channel_finish::<u8, u8>(Ok(12)), Ok(12));
}

struct RecordingPort<'a> {
    expected_key: &'a u8,
    calls: Mutex<Vec<&'static str>>,
    custody: Mutex<VecDeque<bool>>,
    effects: Mutex<VecDeque<Result<String, ChannelFault<u8>>>>,
}

impl<'a> RecordingPort<'a> {
    fn new(
        expected_key: &'a u8,
        custody: &[bool],
        effects: impl IntoIterator<Item = Result<String, ChannelFault<u8>>>,
    ) -> Self {
        Self {
            expected_key,
            calls: Mutex::new(Vec::new()),
            custody: Mutex::new(custody.iter().copied().collect()),
            effects: Mutex::new(effects.into_iter().collect()),
        }
    }
}

#[async_trait::async_trait]
impl ChannelDeliveryPort for RecordingPort<'_> {
    type Key = u8;
    type Qualified = ChannelAttempt;
    type Prepared<'a>
        = &'a ChannelAttempt
    where
        Self: 'a;
    type Failure = u8;

    fn is_current(&self) -> bool {
        self.calls.lock().unwrap().push("custody");
        self.custody.lock().unwrap().pop_front().unwrap()
    }

    async fn qualify(&self, attempt: ChannelAttempt) -> Result<ChannelAttempt, ChannelFault<u8>> {
        self.calls.lock().unwrap().push(match attempt {
            Original => "qualify original",
            Requalification => "qualify replacement",
        });
        Ok(attempt)
    }

    fn prepare<'a>(
        &'a self,
        qualified: &'a ChannelAttempt,
        attempt: ChannelAttempt,
    ) -> Self::Prepared<'a> {
        assert_eq!(*qualified, attempt);
        self.calls.lock().unwrap().push("prepare");
        qualified
    }

    async fn send<'a>(
        &'a self,
        key: &'a u8,
        prepared: Self::Prepared<'a>,
    ) -> Result<String, ChannelFault<u8>> {
        assert_eq!(key, self.expected_key);
        self.calls.lock().unwrap().push(match prepared {
            Original => "send original",
            Requalification => "send replacement",
        });
        self.effects.lock().unwrap().pop_front().unwrap()
    }
}

fn sendable<F: Send>(future: F) -> F {
    future
}

#[tokio::test]
async fn delivery_keeps_custody_and_retries_only_the_conflicted_effect() {
    assert_eq!(
        deliver_channels::<RecordingPort>(None, None).await,
        Err(ProofUnavailable)
    );
    assert_eq!(
        deliver_channels::<RecordingPort>(Some(17), None).await,
        Err(Unavailable)
    );

    let key = 17;
    let port = RecordingPort::new(&key, &[false], []);
    assert_eq!(
        deliver_channels(Some(17), Some(&port)).await,
        Err(CustodyLost)
    );
    assert_eq!(*port.calls.lock().unwrap(), ["custody"]);

    let port = RecordingPort::new(&key, &[true, false], []);
    assert_eq!(
        deliver_channels(Some(17), Some(&port)).await,
        Err(CustodyLost)
    );
    assert_eq!(
        *port.calls.lock().unwrap(),
        ["custody", "qualify original", "prepare", "custody"]
    );

    let port = RecordingPort::new(&key, &[true, true], [Err(Permanent(8))]);
    assert_eq!(
        deliver_channels(Some(17), Some(&port)).await,
        Err(Permanent(8))
    );
    assert_eq!(
        *port.calls.lock().unwrap(),
        [
            "custody",
            "qualify original",
            "prepare",
            "custody",
            "send original"
        ],
    );

    for (effect, expected) in [
        (
            Ok("replacement receipt".into()),
            Ok("replacement receipt".into()),
        ),
        (Err(VersionConflict), Err(ProofUnavailable)),
    ] {
        let port = RecordingPort::new(
            &key,
            &[true, true, true, true],
            [Err(VersionConflict), effect],
        );
        assert_eq!(
            sendable(deliver_channels(Some(17), Some(&port))).await,
            expected
        );
        assert_eq!(
            *port.calls.lock().unwrap(),
            [
                "custody",
                "qualify original",
                "prepare",
                "custody",
                "send original",
                "custody",
                "qualify replacement",
                "prepare",
                "custody",
                "send replacement",
            ],
        );
    }
}

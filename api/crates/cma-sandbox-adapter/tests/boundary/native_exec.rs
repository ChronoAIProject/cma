use cma_sandbox_adapter::{
    runtime_exec::{open, read_ready, RelayOpenError, RelayReadFailure, READY},
    runtime_exec_policy::{relay_success_status, RelayReadinessFailure},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[tokio::test]
async fn relay_keeps_payload_after_the_exact_marker() {
    let (mut writer, mut reader) = tokio::io::duplex(2);
    let send = async {
        writer.write_all(READY).await.unwrap();
        writer.write_all(b"payload").await.unwrap();
        writer.shutdown().await.unwrap();
    };
    let receive = async {
        assert_eq!(
            read_ready(&mut reader, |_| panic!("valid marker")).await,
            Ok(())
        );
        let mut payload = Vec::new();
        reader.read_to_end(&mut payload).await.unwrap();
        assert_eq!(payload, b"payload");
    };
    tokio::time::timeout(std::time::Duration::from_secs(1), async {
        tokio::join!(send, receive);
    })
    .await
    .unwrap();

    for (input, expected) in [
        (&b"CMA"[..], RelayReadinessFailure::Unreadable),
        (&b"CMX"[..], RelayReadinessFailure::Invalid),
    ] {
        let mut observed = None;
        assert_eq!(
            read_ready(&mut &input[..], |failure| observed = Some(failure)).await,
            Err(expected)
        );
        match expected {
            RelayReadinessFailure::Unreadable => {
                assert!(matches!(observed, Some(RelayReadFailure::EndOfStream)))
            }
            RelayReadinessFailure::Invalid => {
                assert!(matches!(observed, Some(RelayReadFailure::InvalidPrefix)))
            }
        }
    }
}

#[test]
fn relay_status_requires_exact_success() {
    assert!(relay_success_status(Some("Success")));
    for status in [None, Some("success"), Some("Failure"), Some("Success ")] {
        assert!(!relay_success_status(status));
    }
}

#[tokio::test]
async fn relay_falls_back_only_on_unreadable_native() {
    use RelayReadinessFailure::{Invalid, Unreadable};
    for (primary, fallback, expected_calls, expected) in [
        (Ok(9), Ok(7), &[false][..], Ok(9)),
        (Err(Invalid), Ok(7), &[false][..], Err(Invalid)),
        (Err(Unreadable), Ok(7), &[false, true][..], Ok(7)),
        (
            Err(Unreadable),
            Err(Unreadable),
            &[false, true][..],
            Err(Unreadable),
        ),
        (
            Err(Unreadable),
            Err(Invalid),
            &[false, true][..],
            Err(Invalid),
        ),
    ] {
        let mut calls = Vec::new();
        let guard = Box::new(17u8);
        let address = std::ptr::from_ref(guard.as_ref());
        let result = open(guard, |legacy, guard: Box<u8>| {
            calls.push(legacy);
            assert_eq!(std::ptr::from_ref(guard.as_ref()), address);
            let outcome = if legacy { fallback } else { primary };
            std::future::ready(
                outcome.map_err(|error| (RelayOpenError::<()>::Readiness(error), guard)),
            )
        })
        .await;
        assert_eq!(calls, expected_calls);
        let actual = result.map_err(|error| match error {
            RelayOpenError::Readiness(value) => value,
            RelayOpenError::Other(()) => panic!("unexpected provider failure"),
        });
        assert_eq!(actual, expected);
    }
    let provider_failure = open((), |legacy, ()| async move {
        assert!(!legacy);
        Err::<(), _>((RelayOpenError::Other("original provider error"), ()))
    })
    .await;
    assert!(matches!(
        provider_failure,
        Err(RelayOpenError::Other("original provider error"))
    ));
}

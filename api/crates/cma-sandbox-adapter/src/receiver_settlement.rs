pub(crate) use crate::native_http_observation::{hyper_failure, kube_failure, transport_failure};
pub use cma_sandbox_contract::receiver_settlement::ReceiverSettlementFailure;

// formal: blocked — Classify the actual reqwest timeout before walking its original error sources. | reqwest and Hyper error chains | Use the checked initial timeout result, inspect the first actual Hyper cause, then pass the same original error to the transport fallback. | receiver_settlement::tests::reqwest_errors_preserve_timeout_hyper_and_fallback_precedence
pub(crate) fn reqwest_failure(error: &reqwest::Error) -> ReceiverSettlementFailure {
    if let Some(failure) =
        cma_sandbox_contract::receiver_settlement::reqwest_observation(error.is_timeout())
    {
        return failure;
    }
    let mut cause = std::error::Error::source(error);
    while let Some(error) = cause {
        if let Some(error) = error.downcast_ref::<hyper::Error>() {
            return hyper_failure(error);
        }
        cause = error.source();
    }
    transport_failure(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ReceiverSettlementFailure as Failure;

    #[test]
    fn kube_dependency_statuses_preserve_terminal_and_unknown_evidence() {
        for (status, expected) in [
            (403, Failure::Invalid),
            (404, Failure::Unclassified),
            (429, Failure::Unavailable),
            (500, Failure::Unclassified),
            (501, Failure::Unclassified),
            (502, Failure::Unavailable),
            (503, Failure::Unavailable),
            (504, Failure::Deadline),
            (505, Failure::Unclassified),
            (599, Failure::Unclassified),
        ] {
            let response = kube::core::Status {
                code: status,
                ..Default::default()
            };
            assert_eq!(
                kube_failure(&kube::Error::Api(Box::new(response))),
                expected
            );
            let upgrade = kube::client::UpgradeConnectionError::ProtocolSwitch(
                http::StatusCode::from_u16(status).unwrap(),
            );
            assert_eq!(
                kube_failure(&kube::Error::UpgradeConnection(upgrade)),
                expected
            );
        }
    }

    #[tokio::test]
    async fn reqwest_errors_preserve_timeout_hyper_and_fallback_precedence() {
        use std::time::Duration;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let waiting = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let waiting_url = format!("http://{}", waiting.local_addr().unwrap());
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let waiting_task = tokio::spawn(async move {
            let (mut stream, _) = waiting.accept().await.unwrap();
            let mut request = [0u8; 64];
            let _ = stream.read(&mut request).await.unwrap();
            std::future::pending::<()>().await;
            drop(stream);
        });
        let timeout = client
            .get(waiting_url)
            .timeout(Duration::from_secs(1))
            .send()
            .await
            .unwrap_err();
        waiting_task.abort();
        assert!(waiting_task.await.unwrap_err().is_cancelled());
        assert!(timeout.is_timeout());
        assert_eq!(reqwest_failure(&timeout), Failure::Deadline);

        let malformed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let malformed_url = format!("http://{}", malformed.local_addr().unwrap());
        let malformed_task = tokio::spawn(async move {
            let (mut stream, _) = malformed.accept().await.unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                request.push(stream.read_u8().await.unwrap());
            }
            stream
                .write_all(b"HTTP/1.1 invalid status\r\n\r\n")
                .await
                .unwrap();
        });
        let invalid = client.get(malformed_url).send().await.unwrap_err();
        malformed_task.await.unwrap();
        assert!(!invalid.is_timeout());
        assert_eq!(reqwest_failure(&invalid), Failure::Invalid);

        let malformed_url = client.get("not an HTTP URL").send().await.unwrap_err();
        assert!(malformed_url.is_builder());
        assert_eq!(reqwest_failure(&malformed_url), Failure::Unclassified);
    }

    #[test]
    fn unreachable_network_and_host_are_transient_but_unclassified_io_is_terminal() {
        use std::io::{Error, ErrorKind};

        for kind in [ErrorKind::NetworkUnreachable, ErrorKind::HostUnreachable] {
            let error = Error::from(kind);
            assert_eq!(transport_failure(&error), Failure::Unavailable);
        }
        assert_eq!(
            transport_failure(&Error::from(ErrorKind::Other)),
            Failure::Unclassified
        );
    }
}

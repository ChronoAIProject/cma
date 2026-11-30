use super::*;

enum Initialization {
    Initialized,
    Stopping,
}

async fn until_stopping(
    admission: &Admission,
    startup: impl Future<Output = Result<Initialization, String>>,
    termination: impl Future<Output = Result<(), String>>,
    startup_started: Instant,
) -> Result<(), String> {
    tokio::pin!(startup, termination);
    let result = tokio::select! {
        biased;
        reason = &mut termination => {
            admission.close();
            // Dropping startup here would cancel admitted provider and store work.
            startup.await.map(|_| ()).and(reason)
        }
        result = &mut startup => match result {
            Ok(Initialization::Stopping) => Ok(()),
            Ok(Initialization::Initialized) => tokio::select! {
                biased;
                reason = &mut termination => reason,
                () = std::future::ready(()) => {
                    if admission.open() {
                        serving_entry(startup_started);
                    }
                    termination.await
                }
            },
            Err(error) => Err(error),
        },
    };
    admission.close();
    result
}

#[cfg(test)]
#[path = "early_tests.rs"]
mod tests;

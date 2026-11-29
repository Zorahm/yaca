//! Opening a stream, and trying again when the provider says to (§5.10).
//!
//! Apart from the turn because the turn is not the only one asking: a
//! subagent talks to the same provider and meets the same 429s.

use std::time::Duration;

use tokio_util::sync::CancellationToken;

use crate::error::ProviderError;
use crate::event::AgentEvent;
use crate::provider::{Provider, ProviderRequest, ProviderStream};

const MAX_ATTEMPTS: u32 = 5;

/// `scheduled` is told about each wait, as the event §5.10 draws a line from.
pub(crate) async fn open(
    provider: &dyn Provider,
    request: ProviderRequest,
    cancel: &CancellationToken,
    scheduled: impl Fn(AgentEvent),
) -> Result<ProviderStream, ProviderError> {
    let mut attempt = 1;
    loop {
        if cancel.is_cancelled() {
            return Err(ProviderError::Network("cancelled".into()));
        }
        let outcome = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(ProviderError::Network("cancelled".into())),
            res = provider.stream(request.clone()) => res,
        };
        match outcome {
            Ok(stream) => return Ok(stream),
            Err(err) if err.is_retryable() && attempt < MAX_ATTEMPTS => {
                let delay = backoff(attempt, retry_after(&err));
                scheduled(AgentEvent::RetryScheduled {
                    attempt: attempt + 1,
                    of: MAX_ATTEMPTS,
                    delay_ms: delay.as_millis() as u32,
                    reason: err.to_string(),
                });
                tokio::select! {
                    _ = tokio::time::sleep(delay) => {}
                    _ = cancel.cancelled() => return Err(err),
                }
                attempt += 1;
            }
            Err(err) => return Err(err),
        }
    }
}

/// Backoff duration for retrying a mid-stream disconnect or transient error.
pub(crate) fn stream_backoff(attempt: u32, err: &ProviderError) -> Duration {
    backoff(attempt, retry_after(err))
}

fn retry_after(err: &ProviderError) -> Option<Duration> {
    match err {
        ProviderError::Http { retry_after_s, .. } => retry_after_s.map(Duration::from_secs),
        _ => None,
    }
}

/// The provider said when to come back — we obey. Otherwise doubling
/// with a cap: five attempts fit into roughly half a minute.
fn backoff(attempt: u32, hinted: Option<Duration>) -> Duration {
    if let Some(d) = hinted {
        return d.min(Duration::from_secs(60));
    }
    Duration::from_millis(500 * 2u64.pow(attempt.min(6) - 1)).min(Duration::from_secs(30))
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;

    struct HangingProvider;

    #[async_trait]
    impl Provider for HangingProvider {
        fn name(&self) -> &str {
            "hanging"
        }

        async fn stream(&self, _req: ProviderRequest) -> Result<ProviderStream, ProviderError> {
            std::future::pending::<()>().await;
            unreachable!()
        }
    }

    #[tokio::test]
    async fn cancelling_interrupts_a_hung_stream_open() {
        let cancel = CancellationToken::new();
        let stopper = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            stopper.cancel();
        });
        let req = ProviderRequest {
            model: "m".into(),
            system: String::new(),
            messages: vec![],
            tools: vec![],
            max_tokens: 100,
            effort: None,
            thinking: false,
        };
        let result = tokio::time::timeout(
            Duration::from_secs(1),
            open(&HangingProvider, req, &cancel, |_| {}),
        )
        .await;
        assert!(result.is_ok(), "open did not stop when cancelled");
        assert!(result.unwrap().is_err());
    }
}

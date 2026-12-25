//! Native Messaging host message loop connecting stdio framing to [`NativeMessagingRouter`].

use crate::backend::IntegrationBackend;
use crate::error::{BridgeError, Result};
use crate::native_messaging::messages::{generate_id, NativeMessagingMessage};
use crate::native_messaging::router::{error_type_name, NativeMessagingRouter};
use crate::native_messaging::stdio::TypeSafeStdioProtocol;
use std::io::{Read, Write};
use std::sync::Arc;

/// Statistics returned after the Native Messaging message loop finishes.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct NativeMessagingHostStats {
    pub messages_handled: usize,
    pub errors_replied: usize,
}

/// Native Messaging host matching Kotlin `NativeMessagingHost.kt`.
pub struct NativeMessagingHost {
    router: NativeMessagingRouter,
}

impl NativeMessagingHost {
    pub fn new(router: NativeMessagingRouter) -> Self {
        Self { router }
    }

    /// Creates a host wired with default handlers (`add`, `ping`) backed by `backend`.
    pub fn with_backend(backend: Arc<dyn IntegrationBackend>) -> Self {
        Self::new(NativeMessagingRouter::with_default_handlers(backend))
    }

    /// Runs the stdio message loop against the real process `stdin` and `stdout`.
    ///
    /// Blocking stdio locks are acquired only inside `tokio::task::spawn_blocking`
    /// closures and never held across `.await` points, so the returned future is `Send`.
    pub async fn run_stdio(&self) -> Result<NativeMessagingHostStats> {
        let mut stats = NativeMessagingHostStats::default();

        loop {
            let received = tokio::task::spawn_blocking(|| {
                let mut channel =
                    TypeSafeStdioProtocol::new(std::io::stdin().lock(), std::io::sink());
                channel.receive()
            })
            .await
            .map_err(|join_err| {
                BridgeError::Backend(format!("stdin reader task failed: {join_err}"))
            })?;

            let request = match received {
                Ok(Some(msg)) => msg,
                Ok(None) => {
                    tracing::debug!("browser closed native messaging input stream");
                    return Ok(stats);
                }
                Err(err) => {
                    tracing::error!(error = %err, "failed to receive native messaging frame");
                    let (reply, recoverable) = build_receive_error_reply(&err);
                    let _ = send_stdout_message(reply).await;
                    stats.errors_replied += 1;
                    if recoverable {
                        continue;
                    }
                    return Err(err);
                }
            };

            let response = self.dispatch_request(&request, &mut stats).await;
            if let Err(err) = send_stdout_message(response).await {
                tracing::error!(error = %err, "failed to send native messaging response");
                return Err(err);
            }
        }
    }

    /// Runs the message loop over arbitrary `Read`/`Write` streams (great for testing).
    pub async fn run_streams<R: Read, W: Write>(
        &self,
        input: R,
        output: W,
    ) -> Result<NativeMessagingHostStats> {
        let mut channel = TypeSafeStdioProtocol::new(input, output);
        let mut stats = NativeMessagingHostStats::default();

        loop {
            let request = match channel.receive() {
                Ok(Some(msg)) => msg,
                Ok(None) => {
                    tracing::debug!("browser closed native messaging input stream");
                    return Ok(stats);
                }
                Err(err) => {
                    tracing::error!(error = %err, "failed to receive native messaging frame");
                    let (reply, recoverable) = build_receive_error_reply(&err);
                    let _ = channel.send(&reply);
                    stats.errors_replied += 1;
                    if recoverable {
                        continue;
                    }
                    return Err(err);
                }
            };

            let response = self.dispatch_request(&request, &mut stats).await;
            if let Err(err) = channel.send(&response) {
                tracing::error!(error = %err, "failed to send native messaging response");
                return Err(err);
            }
        }
    }

    async fn dispatch_request(
        &self,
        request: &NativeMessagingMessage,
        stats: &mut NativeMessagingHostStats,
    ) -> NativeMessagingMessage {
        match self.router.handle(request).await {
            Ok(msg) => {
                if msg.content.is_error {
                    stats.errors_replied += 1;
                } else {
                    stats.messages_handled += 1;
                }
                msg
            }
            Err(err) => {
                tracing::error!(error = %err, id = %request.id, "router failed to handle request");
                stats.errors_replied += 1;
                NativeMessagingMessage::error_reply(
                    request.id.clone(),
                    Some(error_type_name(&err).to_owned()),
                    Some(err.to_string()),
                )
            }
        }
    }
}

async fn send_stdout_message(message: NativeMessagingMessage) -> Result<()> {
    tokio::task::spawn_blocking(move || {
        let mut channel = TypeSafeStdioProtocol::new(std::io::empty(), std::io::stdout().lock());
        channel.send(&message)
    })
    .await
    .map_err(|join_err| BridgeError::Backend(format!("stdout writer task failed: {join_err}")))?
}

fn build_receive_error_reply(err: &BridgeError) -> (NativeMessagingMessage, bool) {
    let recoverable = matches!(
        err,
        BridgeError::Json(_) | BridgeError::InvalidMessageSize { .. } | BridgeError::InvalidUtf8(_)
    );
    let reply = NativeMessagingMessage::error_reply(
        generate_id(),
        Some(error_type_name(err).to_owned()),
        Some(err.to_string()),
    );
    (reply, recoverable)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{AddDownloadsFromIntegration, ApiQueueModel, NewDownloadTask};
    use crate::native_messaging::messages::MessageContent;
    use crate::native_messaging::stdio::StdioProtocol;
    use async_trait::async_trait;
    use std::io::Cursor;

    struct NoopBackend;

    #[async_trait]
    impl IntegrationBackend for NoopBackend {
        async fn add_download_ui(&self, _request: AddDownloadsFromIntegration) -> Result<()> {
            Ok(())
        }
        async fn add_download_headless(&self, _task: NewDownloadTask) -> Result<i64> {
            Ok(1)
        }
        async fn list_queues(&self) -> Result<Vec<ApiQueueModel>> {
            Ok(Vec::new())
        }
    }

    #[test]
    fn run_stdio_future_is_send() {
        fn assert_send<T: Send>(_: T) {}
        let host = NativeMessagingHost::with_backend(Arc::new(NoopBackend));
        assert_send(host.run_stdio());
    }

    #[tokio::test]
    async fn recovers_from_invalid_json_frame_and_handles_next_ping() {
        let mut input = Vec::new();
        {
            let mut proto = StdioProtocol::new(Cursor::new(Vec::<u8>::new()), &mut input);
            proto.write_message("{bad json").unwrap();
            let ping = NativeMessagingMessage {
                id: "B_ok".into(),
                content: MessageContent {
                    action: Some("ping".into()),
                    is_error: false,
                    payload: "null".into(),
                },
            };
            proto
                .write_message(&serde_json::to_string(&ping).unwrap())
                .unwrap();
        }

        let host = NativeMessagingHost::with_backend(Arc::new(NoopBackend));
        let mut output = Vec::new();
        let stats = host
            .run_streams(Cursor::new(input), &mut output)
            .await
            .unwrap();
        assert_eq!(stats.errors_replied, 1);
        assert_eq!(stats.messages_handled, 1);

        let mut reader = TypeSafeStdioProtocol::new(Cursor::new(output), Vec::new());
        let err_reply = reader.receive().unwrap().unwrap();
        assert!(err_reply.content.is_error);
        let ok_reply = reader.receive().unwrap().unwrap();
        assert_eq!(ok_reply.id, "B_ok");
        assert!(!ok_reply.content.is_error);
        assert_eq!(ok_reply.content.payload, "true");
        assert!(reader.receive().unwrap().is_none());
    }
}

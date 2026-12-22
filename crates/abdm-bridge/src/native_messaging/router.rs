//! Native Messaging request router and built-in handlers matching
//! Kotlin `NativeMessagingRouter.kt` and `DefinedHandlers.kt`.

use crate::backend::IntegrationBackend;
use crate::error::{BridgeError, Result};
use crate::models::AddDownloadsFromIntegration;
use crate::native_messaging::messages::{MessageContent, NativeMessagingMessage};
use async_trait::async_trait;
use std::sync::Arc;

/// Handler for one or more Native Messaging actions.
#[async_trait]
pub trait NativeMessagingMessageHandler: Send + Sync {
    /// Returns `true` if this handler accepts the incoming request.
    fn accept(&self, request: &MessageContent) -> bool;

    /// Handles the request and returns a response [`MessageContent`].
    async fn handle(&self, request: &MessageContent) -> Result<MessageContent>;
}

/// Handles `action == "add"` by decoding `AddDownloadsFromIntegration` and
/// forwarding to [`IntegrationBackend::add_download_ui`].
pub struct AddDownloadNativeRequestHandler {
    backend: Arc<dyn IntegrationBackend>,
}

impl AddDownloadNativeRequestHandler {
    pub fn new(backend: Arc<dyn IntegrationBackend>) -> Self {
        Self { backend }
    }
}

#[async_trait]
impl NativeMessagingMessageHandler for AddDownloadNativeRequestHandler {
    fn accept(&self, request: &MessageContent) -> bool {
        request.action.as_deref() == Some("add")
    }

    async fn handle(&self, request: &MessageContent) -> Result<MessageContent> {
        let integration_request = AddDownloadsFromIntegration::from_json_str(&request.payload)?;
        self.backend.add_download_ui(integration_request).await?;
        Ok(MessageContent::boolean(true))
    }
}

/// Handles `action == "ping"` by returning boolean `true`.
pub struct PingNativeRequestHandler;

#[async_trait]
impl NativeMessagingMessageHandler for PingNativeRequestHandler {
    fn accept(&self, request: &MessageContent) -> bool {
        request.action.as_deref() == Some("ping")
    }

    async fn handle(&self, _request: &MessageContent) -> Result<MessageContent> {
        Ok(MessageContent::boolean(true))
    }
}

/// Returns the default handlers matching Kotlin `DefinedNativeMessagingHandlers.getAll`.
pub fn defined_handlers(
    backend: Arc<dyn IntegrationBackend>,
) -> Vec<Arc<dyn NativeMessagingMessageHandler>> {
    vec![
        Arc::new(AddDownloadNativeRequestHandler::new(backend)),
        Arc::new(PingNativeRequestHandler),
    ]
}

/// Dispatches incoming [`NativeMessagingMessage`] envelopes to registered handlers.
pub struct NativeMessagingRouter {
    handlers: Vec<Arc<dyn NativeMessagingMessageHandler>>,
}

impl NativeMessagingRouter {
    pub fn new(handlers: Vec<Arc<dyn NativeMessagingMessageHandler>>) -> Self {
        Self { handlers }
    }

    /// Creates a router pre-populated with all handlers from [`defined_handlers`].
    pub fn with_default_handlers(backend: Arc<dyn IntegrationBackend>) -> Self {
        Self::new(defined_handlers(backend))
    }

    /// Routes `request` to the first matching handler.
    ///
    /// - If no handler accepts `request.content`, returns `Err(BridgeError::HandlerNotFound(_))`.
    /// - If the matched handler fails, returns a response envelope with `is_error = true`
    ///   and the same `request.id` (matching Kotlin `NativeMessagingRouter.kt`).
    pub async fn handle(&self, request: &NativeMessagingMessage) -> Result<NativeMessagingMessage> {
        let handler = self.handlers.iter().find(|h| h.accept(&request.content));
        let Some(handler) = handler else {
            let action = request
                .content
                .action
                .clone()
                .unwrap_or_else(|| "<null>".to_owned());
            return Err(BridgeError::HandlerNotFound(action));
        };

        let content = match handler.handle(&request.content).await {
            Ok(reply) => reply,
            Err(err) => {
                tracing::error!(error = %err, action = ?request.content.action, "native messaging handler failed");
                MessageContent::error(
                    Some(error_type_name(&err).to_owned()),
                    Some(err.to_string()),
                )
            }
        };

        Ok(NativeMessagingMessage {
            id: request.id.clone(),
            content,
        })
    }
}

pub(crate) fn error_type_name(err: &BridgeError) -> &'static str {
    match err {
        BridgeError::Io(_) => "IoError",
        BridgeError::Json(_) => "SerializationException",
        BridgeError::Http(_) | BridgeError::HttpStatus { .. } => "HttpError",
        BridgeError::InvalidMessageSize { .. } | BridgeError::MessageTooLarge { .. } => {
            "IllegalArgumentException"
        }
        BridgeError::UnexpectedEof { .. } => "EOFException",
        BridgeError::InvalidUtf8(_) => "CharacterCodingException",
        BridgeError::HandlerNotFound(_) => "NativeMessagingRouterNotFound",
        BridgeError::Unauthorized => "UnauthorizedException",
        BridgeError::BadRequest(_) => "IllegalArgumentException",
        BridgeError::Backend(_) => "BackendException",
        BridgeError::Config(_) => "ConfigurationException",
        #[cfg(windows)]
        BridgeError::Registry { .. } => "RegistryException",
        #[cfg(not(windows))]
        BridgeError::UnsupportedPlatform => "UnsupportedPlatformException",
    }
}

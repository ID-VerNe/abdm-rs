//! Native Messaging envelope types matching Kotlin `BrowserMessageRequest.kt`.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Prefix used by messages originated from the browser extension.
pub const BROWSER_ID_PREFIX: &str = "B_";

/// Prefix used by messages originated from the native host.
pub const NATIVE_ID_PREFIX: &str = "N_";

/// Generate a new native-originated message ID (`"N_<uuid>"`).
pub fn generate_id() -> String {
    format!("{NATIVE_ID_PREFIX}{}", Uuid::new_v4())
}

/// Top-level Native Messaging JSON envelope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeMessagingMessage {
    pub id: String,
    pub content: MessageContent,
}

impl NativeMessagingMessage {
    pub fn is_from_browser(&self) -> bool {
        self.id.starts_with(BROWSER_ID_PREFIX)
    }

    pub fn is_from_native(&self) -> bool {
        self.id.starts_with(NATIVE_ID_PREFIX)
    }

    pub fn error_reply(id: String, error_type: Option<String>, message: Option<String>) -> Self {
        Self {
            id,
            content: MessageContent::error(error_type, message),
        }
    }
}

/// Envelope body matching Kotlin `NativeMessagingMessage.Content`.
///
/// Note: `payload` is a JSON-encoded **string** (not an inline JSON object)
/// to preserve exact parity with kotlinx.serialization's `encodeToString(payload)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageContent {
    #[serde(default)]
    pub action: Option<String>,
    pub is_error: bool,
    pub payload: String,
}

impl MessageContent {
    pub const TYPE_ERROR: &'static str = "error";

    pub fn create<T: Serialize>(
        payload: &T,
        is_error: bool,
        action: Option<String>,
    ) -> Result<Self, serde_json::Error> {
        Ok(Self {
            action,
            is_error,
            payload: serde_json::to_string(payload)?,
        })
    }

    pub fn boolean(value: bool) -> Self {
        Self {
            action: None,
            is_error: false,
            payload: if value {
                "true".to_owned()
            } else {
                "false".to_owned()
            },
        }
    }

    pub fn error(error_type: Option<String>, message: Option<String>) -> Self {
        let payload = ErrorPayload {
            error_type,
            message,
        };
        let encoded = serde_json::to_string(&payload)
            .unwrap_or_else(|_| r#"{"errorType":null,"message":"serialization error"}"#.to_owned());
        Self {
            action: None,
            is_error: true,
            payload: encoded,
        }
    }
}

/// Serialized JSON structure carried inside `MessageContent::payload` when `is_error == true`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorPayload {
    #[serde(default)]
    pub error_type: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
}

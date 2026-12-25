//! Binary framing for Chrome/Firefox Native Messaging over stdio.
//!
//! Each frame consists of a 4-byte little-endian unsigned integer (`u32`)
//! length prefix followed by exactly that many UTF-8 JSON bytes.

use crate::error::{BridgeError, Result};
use crate::native_messaging::messages::NativeMessagingMessage;
use std::io::{ErrorKind, Read, Write};

/// Maximum message size allowed from native host to browser by Chrome (1 MiB).
pub const MAX_HOST_TO_BROWSER_SIZE: usize = 1024 * 1024;

/// Maximum message size accepted from browser to host (4 MiB, matching Kotlin `StdioProtocol.kt`).
pub const MAX_BROWSER_TO_HOST_SIZE: usize = 4 * 1024 * 1024;

/// Byte-level Native Messaging framing over generic `Read` and `Write` streams.
pub struct StdioProtocol<R, W> {
    input: R,
    output: W,
    max_read_size: usize,
    max_write_size: usize,
}

impl<R: Read, W: Write> StdioProtocol<R, W> {
    /// Creates a protocol handler using Chrome's 1 MiB host->browser limit and
    /// Kotlin's 4 MiB browser->host limit.
    pub fn new(input: R, output: W) -> Self {
        Self {
            input,
            output,
            max_read_size: MAX_BROWSER_TO_HOST_SIZE,
            max_write_size: MAX_HOST_TO_BROWSER_SIZE,
        }
    }

    /// Creates a protocol handler with explicit size limits.
    pub fn with_limits(input: R, output: W, max_read_size: usize, max_write_size: usize) -> Self {
        Self {
            input,
            output,
            max_read_size,
            max_write_size,
        }
    }

    pub fn into_inner(self) -> (R, W) {
        (self.input, self.output)
    }

    /// Reads one length-prefixed UTF-8 message.
    ///
    /// Returns `Ok(None)` on clean EOF at a message boundary (0 bytes read for
    /// the length prefix), matching Kotlin's `NativeMessagingFinished`.
    pub fn read_message(&mut self) -> Result<Option<String>> {
        let mut len_buf = [0u8; 4];
        let mut read = 0usize;
        while read < 4 {
            match self.input.read(&mut len_buf[read..]) {
                Ok(0) => {
                    if read == 0 {
                        return Ok(None);
                    }
                    return Err(BridgeError::UnexpectedEof {
                        context: "message length",
                        expected: 4,
                        got: read,
                    });
                }
                Ok(n) => read += n,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(BridgeError::Io(e)),
            }
        }

        let len = u32::from_le_bytes(len_buf);
        if len == 0 || (len as usize) > self.max_read_size {
            return Err(BridgeError::InvalidMessageSize {
                size: len,
                max: self.max_read_size,
            });
        }

        let expected = len as usize;
        let mut payload = vec![0u8; expected];
        let mut got = 0usize;
        while got < expected {
            match self.input.read(&mut payload[got..]) {
                Ok(0) => {
                    return Err(BridgeError::UnexpectedEof {
                        context: "message payload",
                        expected,
                        got,
                    });
                }
                Ok(n) => got += n,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(BridgeError::Io(e)),
            }
        }

        let text = String::from_utf8(payload)?;
        Ok(Some(text))
    }

    /// Writes one length-prefixed UTF-8 message and flushes the stream.
    pub fn write_message(&mut self, message: &str) -> Result<()> {
        let bytes = message.as_bytes();
        if bytes.len() > self.max_write_size {
            return Err(BridgeError::MessageTooLarge {
                size: bytes.len(),
                max: self.max_write_size,
            });
        }
        let len_u32 = u32::try_from(bytes.len()).map_err(|_| BridgeError::MessageTooLarge {
            size: bytes.len(),
            max: self.max_write_size,
        })?;
        self.output.write_all(&len_u32.to_le_bytes())?;
        self.output.write_all(bytes)?;
        self.output.flush()?;
        Ok(())
    }
}

/// Typed wrapper encoding/decoding [`NativeMessagingMessage`] envelopes.
pub struct TypeSafeStdioProtocol<R, W> {
    inner: StdioProtocol<R, W>,
}

impl<R: Read, W: Write> TypeSafeStdioProtocol<R, W> {
    pub fn new(input: R, output: W) -> Self {
        Self {
            inner: StdioProtocol::new(input, output),
        }
    }

    pub fn with_limits(input: R, output: W, max_read_size: usize, max_write_size: usize) -> Self {
        Self {
            inner: StdioProtocol::with_limits(input, output, max_read_size, max_write_size),
        }
    }

    pub fn into_inner(self) -> (R, W) {
        self.inner.into_inner()
    }

    /// Reads and deserializes the next [`NativeMessagingMessage`], or `Ok(None)` at clean EOF.
    pub fn receive(&mut self) -> Result<Option<NativeMessagingMessage>> {
        let Some(raw) = self.inner.read_message()? else {
            return Ok(None);
        };
        let msg: NativeMessagingMessage = serde_json::from_str(&raw)?;
        Ok(Some(msg))
    }

    /// Serializes and writes a [`NativeMessagingMessage`].
    pub fn send(&mut self, message: &NativeMessagingMessage) -> Result<()> {
        let raw = serde_json::to_string(message)?;
        self.inner.write_message(&raw)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn round_trip_single_and_multi_messages_with_utf8_cjk() {
        let mut wire = Vec::new();
        {
            let mut proto = StdioProtocol::new(Cursor::new(Vec::<u8>::new()), &mut wire);
            proto
                .write_message(r#"{"msg":"你好世界-file.zip"}"#)
                .unwrap();
            proto.write_message(r#"{"msg":"second"}"#).unwrap();
        }

        let mut reader = StdioProtocol::new(Cursor::new(wire), Vec::new());
        assert_eq!(
            reader.read_message().unwrap().as_deref(),
            Some(r#"{"msg":"你好世界-file.zip"}"#)
        );
        assert_eq!(
            reader.read_message().unwrap().as_deref(),
            Some(r#"{"msg":"second"}"#)
        );
        assert_eq!(reader.read_message().unwrap(), None);
    }

    #[test]
    fn empty_stream_returns_none_cleanly() {
        let mut reader = StdioProtocol::new(Cursor::new(Vec::<u8>::new()), Vec::new());
        assert_eq!(reader.read_message().unwrap(), None);
    }

    #[test]
    fn rejects_zero_and_oversized_incoming_frames() {
        let zero = 0u32.to_le_bytes().to_vec();
        let mut reader = StdioProtocol::new(Cursor::new(zero), Vec::new());
        assert!(matches!(
            reader.read_message(),
            Err(BridgeError::InvalidMessageSize { size: 0, .. })
        ));

        let too_big = ((MAX_BROWSER_TO_HOST_SIZE as u32) + 1)
            .to_le_bytes()
            .to_vec();
        let mut reader = StdioProtocol::new(Cursor::new(too_big), Vec::new());
        assert!(matches!(
            reader.read_message(),
            Err(BridgeError::InvalidMessageSize { .. })
        ));
    }

    #[test]
    fn rejects_oversized_outgoing_frame_above_1mib() {
        let big = "a".repeat(MAX_HOST_TO_BROWSER_SIZE + 1);
        let mut writer = StdioProtocol::new(Cursor::new(Vec::<u8>::new()), Vec::new());
        assert!(matches!(
            writer.write_message(&big),
            Err(BridgeError::MessageTooLarge { .. })
        ));
    }

    #[test]
    fn rejects_truncated_length_and_payload() {
        let mut reader = StdioProtocol::new(Cursor::new(vec![1u8, 0u8]), Vec::new());
        assert!(matches!(
            reader.read_message(),
            Err(BridgeError::UnexpectedEof {
                context: "message length",
                expected: 4,
                got: 2
            })
        ));

        let mut frame = 10u32.to_le_bytes().to_vec();
        frame.extend_from_slice(b"abc");
        let mut reader = StdioProtocol::new(Cursor::new(frame), Vec::new());
        assert!(matches!(
            reader.read_message(),
            Err(BridgeError::UnexpectedEof {
                context: "message payload",
                expected: 10,
                got: 3
            })
        ));
    }

    #[test]
    fn rejects_invalid_utf8_payload() {
        let mut frame = 2u32.to_le_bytes().to_vec();
        frame.extend_from_slice(&[0xff, 0xfe]);
        let mut reader = StdioProtocol::new(Cursor::new(frame), Vec::new());
        assert!(matches!(
            reader.read_message(),
            Err(BridgeError::InvalidUtf8(_))
        ));
    }
}

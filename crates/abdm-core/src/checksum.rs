//! File checksum parsing, normalization, comparison, and streaming verification.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use md5::Md5;
use serde::{Deserialize, Serialize};
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha512};
use tokio::io::AsyncReadExt;

/// Fixed chunk size used when streaming files during checksum computation (64 KiB).
pub const CHECKSUM_BUFFER_SIZE: usize = 64 * 1024;

/// Supported cryptographic/integrity hash algorithms for file verification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum ChecksumAlgorithm {
    #[default]
    Sha256,
    Sha512,
    Sha1,
    Md5,
}

impl ChecksumAlgorithm {
    /// All supported algorithms in UI display order (SHA-256 first as default).
    pub const ALL: [Self; 4] = [Self::Sha256, Self::Sha512, Self::Sha1, Self::Md5];

    /// Canonical lowercase prefix used in persisted `file_checksum` values.
    pub const fn prefix(self) -> &'static str {
        match self {
            Self::Sha256 => "sha256",
            Self::Sha512 => "sha512",
            Self::Sha1 => "sha1",
            Self::Md5 => "md5",
        }
    }

    /// Human-readable algorithm name for UI labels.
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Sha256 => "SHA-256",
            Self::Sha512 => "SHA-512",
            Self::Sha1 => "SHA-1",
            Self::Md5 => "MD5",
        }
    }

    /// Expected hexadecimal digest length in ASCII characters.
    pub const fn hex_len(self) -> usize {
        match self {
            Self::Sha256 => 64,
            Self::Sha512 => 128,
            Self::Sha1 => 40,
            Self::Md5 => 32,
        }
    }

    /// Parse an algorithm prefix such as `"sha256"`, `"SHA-256"`, `"md5"`, `"SHA-1"`.
    pub fn from_prefix(raw: &str) -> Option<Self> {
        let normalized: String = raw
            .trim()
            .chars()
            .filter(|c| !matches!(c, '-' | '_' | ' '))
            .map(|c| c.to_ascii_lowercase())
            .collect();
        match normalized.as_str() {
            "sha256" => Some(Self::Sha256),
            "sha512" => Some(Self::Sha512),
            "sha1" => Some(Self::Sha1),
            "md5" => Some(Self::Md5),
            _ => None,
        }
    }

    /// Infer the algorithm from a raw hexadecimal digest's character length.
    pub const fn detect_from_hex_len(len: usize) -> Option<Self> {
        match len {
            64 => Some(Self::Sha256),
            128 => Some(Self::Sha512),
            40 => Some(Self::Sha1),
            32 => Some(Self::Md5),
            _ => None,
        }
    }
}

impl fmt::Display for ChecksumAlgorithm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.display_name())
    }
}

/// Errors returned when parsing a user-supplied checksum string.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ChecksumParseError {
    #[error("checksum is empty")]
    Empty,
    #[error("unsupported checksum algorithm: {0}")]
    UnknownAlgorithm(String),
    #[error("checksum contains non-hexadecimal characters")]
    InvalidHex,
    #[error("invalid {algorithm} checksum length: expected {expected} hex chars, got {actual}")]
    InvalidLength {
        algorithm: ChecksumAlgorithm,
        expected: usize,
        actual: usize,
    },
    #[error("unrecognized checksum length ({0} hex chars); expected 32 (MD5), 40 (SHA-1), 64 (SHA-256), or 128 (SHA-512)")]
    UnrecognizedLength(usize),
}

/// A parsed, normalized file checksum (`<algorithm>:<lowercase_hex>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChecksum {
    pub algorithm: ChecksumAlgorithm,
    pub value: String,
}

impl FileChecksum {
    /// Parse either a prefixed string (`sha256:<hex>`, `SHA-512: <hex>`, ...)
    /// or a raw hex string whose algorithm is inferred from its length.
    pub fn parse(raw: &str) -> Result<Self, ChecksumParseError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(ChecksumParseError::Empty);
        }

        if let Some((prefix, rest)) = trimmed.split_once(':') {
            let algorithm = ChecksumAlgorithm::from_prefix(prefix)
                .ok_or_else(|| ChecksumParseError::UnknownAlgorithm(prefix.trim().to_string()))?;
            let hex_part = rest.trim();
            if hex_part.is_empty() || !hex_part.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(ChecksumParseError::InvalidHex);
            }
            if hex_part.len() != algorithm.hex_len() {
                return Err(ChecksumParseError::InvalidLength {
                    algorithm,
                    expected: algorithm.hex_len(),
                    actual: hex_part.len(),
                });
            }
            return Ok(Self {
                algorithm,
                value: hex_part.to_ascii_lowercase(),
            });
        }

        if !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(ChecksumParseError::InvalidHex);
        }
        let algorithm = ChecksumAlgorithm::detect_from_hex_len(trimmed.len())
            .ok_or(ChecksumParseError::UnrecognizedLength(trimmed.len()))?;
        Ok(Self {
            algorithm,
            value: trimmed.to_ascii_lowercase(),
        })
    }

    /// Canonical persisted representation (`"<prefix>:<lowercase_hex>"`).
    pub fn to_storage_string(&self) -> String {
        format!("{}:{}", self.algorithm.prefix(), self.value)
    }

    /// Case- and whitespace-insensitive comparison against a raw hex digest.
    pub fn matches_hex(&self, other_hex: &str) -> bool {
        self.value.eq_ignore_ascii_case(other_hex.trim())
    }
}

impl fmt::Display for FileChecksum {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.algorithm.prefix(), self.value)
    }
}

/// Normalize an optional user checksum input for storage in `DownloadItem::file_checksum`.
///
/// Empty/whitespace-only strings return `Ok(None)` (clears any saved checksum).
/// Non-empty strings are validated and normalized to `"<algo>:<lowercase_hex>"`.
pub fn normalize_checksum_input(raw: &str) -> Result<Option<String>, ChecksumParseError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    FileChecksum::parse(trimmed).map(|c| Some(c.to_storage_string()))
}

/// Structured result of comparing a user-supplied expected checksum against a computed digest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChecksumComparison {
    /// Expected input is empty or whitespace-only.
    NoExpected,
    /// Parsed expected checksum uses the same algorithm and matches the computed digest.
    Matches,
    /// Parsed expected checksum uses the same algorithm but has a different digest.
    DoesNotMatch,
    /// Parsed expected checksum is valid, but specifies a different algorithm than was computed.
    AlgorithmMismatch {
        expected: ChecksumAlgorithm,
        computed: ChecksumAlgorithm,
    },
    /// Expected input is non-empty but could not be parsed as a valid checksum.
    InvalidExpected,
}

/// Compare an expected checksum input (prefixed or raw hex) against a computed digest.
///
/// Comparison ignores leading/trailing whitespace and ASCII letter case.
pub fn compare_checksum_expected(
    expected_input: &str,
    computed_hex: &str,
    computed_algorithm: ChecksumAlgorithm,
) -> ChecksumComparison {
    let trimmed = expected_input.trim();
    if trimmed.is_empty() {
        return ChecksumComparison::NoExpected;
    }
    match FileChecksum::parse(trimmed) {
        Ok(parsed) if parsed.algorithm != computed_algorithm => {
            ChecksumComparison::AlgorithmMismatch {
                expected: parsed.algorithm,
                computed: computed_algorithm,
            }
        }
        Ok(parsed) if parsed.matches_hex(computed_hex) => ChecksumComparison::Matches,
        Ok(_) => ChecksumComparison::DoesNotMatch,
        Err(_) => ChecksumComparison::InvalidExpected,
    }
}

/// Progress update emitted while streaming a file for checksum calculation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChecksumProgress {
    pub bytes_read: u64,
    pub total_bytes: u64,
    pub percent: u8,
}

/// Errors produced during streaming file checksum computation.
#[derive(Debug, thiserror::Error)]
pub enum ChecksumError {
    #[error("file not found: {0}")]
    FileMissing(PathBuf),
    #[error("checksum calculation canceled")]
    Canceled,
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

enum StreamingHasher {
    Sha256(Sha256),
    Sha512(Sha512),
    Sha1(Sha1),
    Md5(Md5),
}

impl StreamingHasher {
    fn new(algorithm: ChecksumAlgorithm) -> Self {
        match algorithm {
            ChecksumAlgorithm::Sha256 => Self::Sha256(Sha256::new()),
            ChecksumAlgorithm::Sha512 => Self::Sha512(Sha512::new()),
            ChecksumAlgorithm::Sha1 => Self::Sha1(Sha1::new()),
            ChecksumAlgorithm::Md5 => Self::Md5(Md5::new()),
        }
    }

    fn update(&mut self, chunk: &[u8]) {
        match self {
            Self::Sha256(h) => h.update(chunk),
            Self::Sha512(h) => h.update(chunk),
            Self::Sha1(h) => h.update(chunk),
            Self::Md5(h) => h.update(chunk),
        }
    }

    fn finalize_hex(self) -> String {
        match self {
            Self::Sha256(h) => hex::encode(h.finalize()),
            Self::Sha512(h) => hex::encode(h.finalize()),
            Self::Sha1(h) => hex::encode(h.finalize()),
            Self::Md5(h) => hex::encode(h.finalize()),
        }
    }
}

/// Stream a file in fixed-size 64 KiB chunks to compute its checksum asynchronously.
///
/// Checks `cancel` between chunks and yields periodically so active downloads and UI
/// responsiveness are never starved.
pub async fn compute_file_checksum<F>(
    path: &Path,
    algorithm: ChecksumAlgorithm,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> std::result::Result<FileChecksum, ChecksumError>
where
    F: FnMut(ChecksumProgress),
{
    if cancel.load(Ordering::Relaxed) {
        return Err(ChecksumError::Canceled);
    }

    let mut file = match tokio::fs::File::open(path).await {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(ChecksumError::FileMissing(path.to_path_buf()));
        }
        Err(e) => return Err(ChecksumError::Io(e)),
    };

    let total_bytes = file.metadata().await?.len();
    let mut hasher = StreamingHasher::new(algorithm);
    let mut buf = vec![0u8; CHECKSUM_BUFFER_SIZE];
    let mut bytes_read: u64 = 0;
    let mut last_percent: u8 = 0;
    let mut chunks: u64 = 0;

    on_progress(ChecksumProgress {
        bytes_read: 0,
        total_bytes,
        percent: 0,
    });

    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(ChecksumError::Canceled);
        }

        let n = file.read(&mut buf).await?;
        if n == 0 {
            break;
        }

        hasher.update(&buf[..n]);
        bytes_read = bytes_read.saturating_add(n as u64);
        chunks = chunks.saturating_add(1);

        let percent = bytes_read
            .saturating_mul(100)
            .checked_div(total_bytes)
            .map_or(100, |p| p.min(100) as u8);

        if percent != last_percent || bytes_read == total_bytes {
            last_percent = percent;
            on_progress(ChecksumProgress {
                bytes_read,
                total_bytes,
                percent,
            });
        }

        // Yield every 1 MiB (16 * 64 KiB) to keep runtime cooperative.
        if chunks.is_multiple_of(16) {
            tokio::task::yield_now().await;
        }
    }

    if cancel.load(Ordering::Relaxed) {
        return Err(ChecksumError::Canceled);
    }

    if last_percent < 100 {
        on_progress(ChecksumProgress {
            bytes_read,
            total_bytes,
            percent: 100,
        });
    }

    Ok(FileChecksum {
        algorithm,
        value: hasher.finalize_hex(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    const EMPTY_MD5: &str = "d41d8cd98f00b204e9800998ecf8427e";
    const EMPTY_SHA1: &str = "da39a3ee5e6b4b0d3255bfef95601890afd80709";
    const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    const EMPTY_SHA512: &str = "cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e";

    #[test]
    fn parses_prefixed_and_raw_checksums_and_detects_algorithm() {
        let sha256_prefixed =
            FileChecksum::parse(&format!("  SHA-256: {}  ", EMPTY_SHA256.to_uppercase())).unwrap();
        assert_eq!(sha256_prefixed.algorithm, ChecksumAlgorithm::Sha256);
        assert_eq!(sha256_prefixed.value, EMPTY_SHA256);
        assert_eq!(
            sha256_prefixed.to_storage_string(),
            format!("sha256:{EMPTY_SHA256}")
        );

        let sha512_raw = FileChecksum::parse(EMPTY_SHA512).unwrap();
        assert_eq!(sha512_raw.algorithm, ChecksumAlgorithm::Sha512);
        assert_eq!(sha512_raw.value, EMPTY_SHA512);

        let sha1_raw = FileChecksum::parse(&EMPTY_SHA1.to_uppercase()).unwrap();
        assert_eq!(sha1_raw.algorithm, ChecksumAlgorithm::Sha1);
        assert_eq!(sha1_raw.value, EMPTY_SHA1);

        let md5_prefixed = FileChecksum::parse(&format!("md5:{EMPTY_MD5}")).unwrap();
        assert_eq!(md5_prefixed.algorithm, ChecksumAlgorithm::Md5);
        assert_eq!(md5_prefixed.value, EMPTY_MD5);
    }

    #[test]
    fn rejects_invalid_checksum_inputs() {
        assert_eq!(FileChecksum::parse("   "), Err(ChecksumParseError::Empty));
        assert!(matches!(
            FileChecksum::parse("blake3:abcdef"),
            Err(ChecksumParseError::UnknownAlgorithm(_))
        ));
        assert_eq!(
            FileChecksum::parse("sha256:zzzz"),
            Err(ChecksumParseError::InvalidHex)
        );
        assert_eq!(
            FileChecksum::parse("sha256:deadbeef"),
            Err(ChecksumParseError::InvalidLength {
                algorithm: ChecksumAlgorithm::Sha256,
                expected: 64,
                actual: 8,
            })
        );
        assert_eq!(
            FileChecksum::parse("deadbeef"),
            Err(ChecksumParseError::UnrecognizedLength(8))
        );
    }

    #[test]
    fn normalizes_and_compares_case_and_whitespace_insensitively() {
        assert_eq!(normalize_checksum_input("   ").unwrap(), None);
        assert_eq!(
            normalize_checksum_input(&format!("  {} \n", EMPTY_MD5.to_uppercase())).unwrap(),
            Some(format!("md5:{EMPTY_MD5}"))
        );

        assert_eq!(
            compare_checksum_expected("", EMPTY_SHA256, ChecksumAlgorithm::Sha256),
            ChecksumComparison::NoExpected
        );
        assert_eq!(
            compare_checksum_expected(
                &format!("  SHA256: {}  ", EMPTY_SHA256.to_uppercase()),
                EMPTY_SHA256,
                ChecksumAlgorithm::Sha256
            ),
            ChecksumComparison::Matches
        );
        assert_eq!(
            compare_checksum_expected(
                &EMPTY_SHA256.to_uppercase(),
                EMPTY_SHA256,
                ChecksumAlgorithm::Sha256
            ),
            ChecksumComparison::Matches
        );
        assert_eq!(
            compare_checksum_expected(&"a".repeat(64), EMPTY_SHA256, ChecksumAlgorithm::Sha256),
            ChecksumComparison::DoesNotMatch
        );
        assert_eq!(
            compare_checksum_expected(
                &format!("md5:{EMPTY_MD5}"),
                EMPTY_SHA256,
                ChecksumAlgorithm::Sha256
            ),
            ChecksumComparison::AlgorithmMismatch {
                expected: ChecksumAlgorithm::Md5,
                computed: ChecksumAlgorithm::Sha256,
            }
        );
        assert_eq!(
            compare_checksum_expected("not-a-valid-hash", EMPTY_SHA256, ChecksumAlgorithm::Sha256),
            ChecksumComparison::InvalidExpected
        );
        assert_eq!(
            compare_checksum_expected("sha256:deadbeef", EMPTY_SHA256, ChecksumAlgorithm::Sha256),
            ChecksumComparison::InvalidExpected
        );
    }

    #[tokio::test]
    async fn computes_all_supported_algorithms_and_reports_progress() {
        let dir = tempfile::tempdir().unwrap();
        let empty_path = dir.path().join("empty.bin");
        tokio::fs::write(&empty_path, b"").await.unwrap();

        let cancel = AtomicBool::new(false);
        for (algo, expected) in [
            (ChecksumAlgorithm::Md5, EMPTY_MD5),
            (ChecksumAlgorithm::Sha1, EMPTY_SHA1),
            (ChecksumAlgorithm::Sha256, EMPTY_SHA256),
            (ChecksumAlgorithm::Sha512, EMPTY_SHA512),
        ] {
            let mut percents = Vec::new();
            let res = compute_file_checksum(&empty_path, algo, &cancel, |p| {
                percents.push(p.percent);
            })
            .await
            .unwrap();
            assert_eq!(res.algorithm, algo);
            assert_eq!(res.value, expected);
            assert_eq!(percents.first().copied(), Some(0));
            assert_eq!(percents.last().copied(), Some(100));
        }

        // Multi-chunk file (> 3 * CHECKSUM_BUFFER_SIZE) verifies streaming progress.
        let large_path = dir.path().join("large.bin");
        let payload = vec![b'A'; CHECKSUM_BUFFER_SIZE * 4 + 123];
        tokio::fs::write(&large_path, &payload).await.unwrap();

        let mut updates = Vec::new();
        let computed =
            compute_file_checksum(&large_path, ChecksumAlgorithm::Sha256, &cancel, |p| {
                updates.push(p);
            })
            .await
            .unwrap();

        let expected_sha256 = hex::encode(Sha256::digest(&payload));
        assert_eq!(computed.value, expected_sha256);
        assert!(updates.len() >= 3);
        assert_eq!(updates.first().unwrap().percent, 0);
        assert_eq!(updates.last().unwrap().percent, 100);
        assert_eq!(updates.last().unwrap().bytes_read, payload.len() as u64);
    }

    #[tokio::test]
    async fn reports_missing_file_and_supports_cancellation() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("does-not-exist.iso");
        let cancel = AtomicBool::new(false);

        let err = compute_file_checksum(&missing, ChecksumAlgorithm::Sha256, &cancel, |_| {})
            .await
            .unwrap_err();
        assert!(matches!(err, ChecksumError::FileMissing(_)));

        // Pre-canceled flag aborts immediately.
        let data_path = dir.path().join("cancel.bin");
        tokio::fs::write(&data_path, vec![0x42u8; CHECKSUM_BUFFER_SIZE * 4])
            .await
            .unwrap();
        cancel.store(true, Ordering::Relaxed);
        let err = compute_file_checksum(&data_path, ChecksumAlgorithm::Sha256, &cancel, |_| {})
            .await
            .unwrap_err();
        assert!(matches!(err, ChecksumError::Canceled));

        // Mid-stream cancellation via progress callback.
        let mid_cancel = Arc::new(AtomicBool::new(false));
        let mid_cancel_cb = Arc::clone(&mid_cancel);
        let err = compute_file_checksum(&data_path, ChecksumAlgorithm::Sha256, &mid_cancel, |p| {
            if p.bytes_read > 0 {
                mid_cancel_cb.store(true, Ordering::Relaxed);
            }
        })
        .await
        .unwrap_err();
        assert!(matches!(err, ChecksumError::Canceled));
    }
}

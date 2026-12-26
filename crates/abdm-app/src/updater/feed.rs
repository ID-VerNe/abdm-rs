//! Signed release manifest parsing, Ed25519 verification, and GitHub API fallback.

use std::collections::HashMap;

use abdm_engine::{HttpDownloaderClient, RequestCredentials};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use reqwest::Method;
use serde::Deserialize;

use super::types::{is_newer_version, UpdateInfo};

/// GitHub repository that hosts releases for this app.
pub(super) const GITHUB_REPO: &str = "ID-VerNe/abdm-rs";
/// Context string signed together with the version and `SHA256SUMS`.
pub(super) const SIGNING_CONTEXT: &str = "abdm-rs release ";

/// Embedded Ed25519 public key matching the `UPDATE_SIGNING_KEY` repository secret.
/// Rotate both together (release workflow + this constant).
pub(super) const EMBEDDED_PUBLIC_KEY_B64: &str = "uGN+jxFwUENcJMV7DzEZBEpdLCO/nF/Dt9hn4F9CSLY=";

/// URLs used for update discovery. Tests override these with a local mock server.
#[derive(Debug, Clone)]
pub struct UpdateEndpoints {
    pub manifest_url: String,
    pub api_url: String,
    pub releases_page: String,
}

impl Default for UpdateEndpoints {
    fn default() -> Self {
        Self {
            manifest_url: format!(
                "https://github.com/{GITHUB_REPO}/releases/latest/download/update.json"
            ),
            api_url: format!("https://api.github.com/repos/{GITHUB_REPO}/releases/latest"),
            releases_page: format!("https://github.com/{GITHUB_REPO}/releases"),
        }
    }
}

#[derive(Debug, Deserialize)]
struct UpdateManifest {
    version: String,
    #[serde(default)]
    notes: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    installer: Option<ManifestAsset>,
    #[serde(default)]
    signed: Option<SignedBlock>,
}

#[derive(Debug, Deserialize)]
struct ManifestAsset {
    name: String,
    url: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    sha256: String,
}

#[derive(Debug, Deserialize)]
struct SignedBlock {
    sums: String,
    sig: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct GithubRelease {
    pub(crate) tag_name: String,
    #[serde(default)]
    pub(crate) html_url: Option<String>,
    #[serde(default)]
    pub(crate) body: String,
    #[serde(default)]
    pub(crate) assets: Vec<GithubAsset>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct GithubAsset {
    pub(crate) name: String,
    pub(crate) browser_download_url: String,
    #[serde(default)]
    pub(crate) size: u64,
}

enum FeedError {
    Unavailable(anyhow::Error),
    Security(anyhow::Error),
}

/// Decodes the embedded Ed25519 public key.
pub fn embedded_public_key() -> anyhow::Result<[u8; 32]> {
    decode_public_key(EMBEDDED_PUBLIC_KEY_B64)
}

pub(crate) fn decode_public_key(b64: &str) -> anyhow::Result<[u8; 32]> {
    let bytes = BASE64
        .decode(b64.trim())
        .map_err(|e| anyhow::anyhow!("invalid update public key base64: {e}"))?;
    bytes
        .try_into()
        .map_err(|_| anyhow::anyhow!("update public key must be 32 bytes"))
}

/// Verifies an Ed25519 signature over `"abdm-rs release {version}\n{sums}"`.
pub fn verify_signed_sums(
    version: &str,
    sums: &str,
    signature_b64: &str,
    public_key: &[u8; 32],
) -> anyhow::Result<()> {
    let signature_bytes = BASE64
        .decode(signature_b64.trim())
        .map_err(|e| anyhow::anyhow!("invalid SHA256SUMS signature base64: {e}"))?;
    let signature = Signature::from_slice(&signature_bytes)
        .map_err(|e| anyhow::anyhow!("invalid Ed25519 signature length: {e}"))?;
    let key = VerifyingKey::from_bytes(public_key)
        .map_err(|e| anyhow::anyhow!("invalid Ed25519 public key: {e}"))?;
    let message = format!("{SIGNING_CONTEXT}{version}\n{sums}");
    key.verify(message.as_bytes(), &signature)
        .map_err(|_| anyhow::anyhow!("update signature verification failed"))
}

/// Parses `SHA256SUMS` (`<64-hex>  <filename>` per line) into a filename -> hash map.
pub fn parse_sha256sums(sums: &str) -> anyhow::Result<HashMap<String, String>> {
    let mut map = HashMap::new();
    for (index, raw_line) in sums.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let (Some(hash), Some(name), None) = (parts.next(), parts.next(), parts.next()) else {
            anyhow::bail!("malformed SHA256SUMS line {}", index + 1);
        };
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            anyhow::bail!("invalid SHA-256 digest on SHA256SUMS line {}", index + 1);
        }
        let name = name.trim_start_matches('*');
        if name.is_empty() {
            anyhow::bail!("missing filename on SHA256SUMS line {}", index + 1);
        }
        map.insert(name.to_string(), hash.to_ascii_lowercase());
    }
    if map.is_empty() {
        anyhow::bail!("SHA256SUMS is empty");
    }
    Ok(map)
}

/// Evaluates a signed `update.json` payload against `current`.
pub fn evaluate_update_manifest(
    json: &str,
    current: &str,
    public_key: &[u8; 32],
) -> anyhow::Result<Option<UpdateInfo>> {
    let manifest: UpdateManifest = serde_json::from_str(json)?;
    let version = manifest
        .version
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_string();
    if version.is_empty() || !is_newer_version(&version, current) {
        return Ok(None);
    }
    let signed = manifest
        .signed
        .ok_or_else(|| anyhow::anyhow!("update manifest is missing signed checksums"))?;
    verify_signed_sums(&version, &signed.sums, &signed.sig, public_key)?;
    let sums = parse_sha256sums(&signed.sums)?;

    let (download_url, asset_name, asset_size, sha256) = match manifest.installer {
        None => (None, None, None, None),
        Some(asset) => {
            let name = asset.name.trim().to_string();
            let url = asset.url.trim().to_string();
            if name.is_empty() || url.is_empty() {
                anyhow::bail!("update manifest installer entry is incomplete");
            }
            let hash = sums.get(&name).cloned().ok_or_else(|| {
                anyhow::anyhow!("installer {name} is missing from signed SHA256SUMS")
            })?;
            if !asset.sha256.trim().is_empty() && !asset.sha256.trim().eq_ignore_ascii_case(&hash) {
                anyhow::bail!("manifest installer sha256 does not match signed SHA256SUMS");
            }
            (
                Some(url),
                Some(sanitize_asset_name(&name)),
                (asset.size > 0).then_some(asset.size),
                Some(hash),
            )
        }
    };
    let html_url = validate_release_html_url(&manifest.html_url).unwrap_or_else(|| {
        format!(
            "{}/tag/v{version}",
            UpdateEndpoints::default().releases_page
        )
    });
    Ok(Some(UpdateInfo {
        version,
        html_url,
        download_url,
        asset_name,
        asset_size,
        sha256,
        notes: manifest.notes,
    }))
}

/// Extracts update info from the raw GitHub "latest release" JSON payload (no checksum).
#[cfg(test)]
pub fn evaluate_latest_release(json: &str, current: &str) -> anyhow::Result<Option<UpdateInfo>> {
    let release: GithubRelease = serde_json::from_str(json)?;
    Ok(evaluate_release(release, current))
}

pub(crate) fn evaluate_release(release: GithubRelease, current: &str) -> Option<UpdateInfo> {
    let tag = release.tag_name.trim().to_string();
    if tag.is_empty() || !is_newer_version(&tag, current) {
        return None;
    }
    let version = tag.trim_start_matches(['v', 'V']).to_string();
    let asset = select_installer_asset(&release.assets);
    let html_url = release
        .html_url
        .as_deref()
        .and_then(validate_release_html_url)
        .unwrap_or_else(|| format!("{}/tag/{tag}", UpdateEndpoints::default().releases_page));
    Some(UpdateInfo {
        version,
        html_url,
        download_url: asset.map(|a| a.browser_download_url.clone()),
        asset_name: asset.map(|a| sanitize_asset_name(&a.name)),
        asset_size: asset.and_then(|a| (a.size > 0).then_some(a.size)),
        sha256: None,
        notes: release.body,
    })
}

fn validate_release_html_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return None;
    }
    let parsed = url::Url::parse(trimmed).ok()?;
    if parsed.scheme() != "https"
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.port().is_some()
    {
        return None;
    }
    if !parsed
        .host_str()
        .is_some_and(|h| h.eq_ignore_ascii_case("github.com"))
    {
        return None;
    }
    let expected_prefix = format!("/{GITHUB_REPO}/");
    if !parsed.path().starts_with(&expected_prefix) {
        return None;
    }
    Some(trimmed.to_string())
}

/// Prefers the Inno Setup installer (`*setup*.exe`), then any `.exe` asset.
pub(crate) fn select_installer_asset(assets: &[GithubAsset]) -> Option<&GithubAsset> {
    assets
        .iter()
        .find(|a| {
            let lower = a.name.to_ascii_lowercase();
            lower.ends_with(".exe") && lower.contains("setup")
        })
        .or_else(|| {
            assets
                .iter()
                .find(|a| a.name.to_ascii_lowercase().ends_with(".exe"))
        })
}

fn find_asset<'a>(assets: &'a [GithubAsset], name: &str) -> Option<&'a GithubAsset> {
    assets.iter().find(|a| a.name.eq_ignore_ascii_case(name))
}

/// Restricts asset names to a safe single path segment.
pub(crate) fn sanitize_asset_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .collect();
    let trimmed = cleaned.trim_matches('.');
    if trimmed.len() >= 5 && trimmed.to_ascii_lowercase().ends_with(".exe") {
        trimmed.to_string()
    } else {
        "abdm-rs-setup.exe".to_string()
    }
}

async fn get_text(
    client: &HttpDownloaderClient,
    url: &str,
    accept: &str,
    user_agent: &str,
) -> anyhow::Result<(u16, String)> {
    let mut creds = RequestCredentials::new(url);
    creds.user_agent = Some(user_agent.to_string());
    creds.headers = Some(HashMap::from([("Accept".to_string(), accept.to_string())]));
    let (resp, info) = client.send(Method::GET, &creds, None).await?;
    let body = resp.text().await?;
    Ok((info.status_code, body))
}

async fn fetch_from_manifest(
    client: &HttpDownloaderClient,
    endpoints: &UpdateEndpoints,
    public_key: &[u8; 32],
    current: &str,
    user_agent: &str,
) -> Result<Option<UpdateInfo>, FeedError> {
    let (status, body) = get_text(
        client,
        &endpoints.manifest_url,
        "application/json",
        user_agent,
    )
    .await
    .map_err(FeedError::Unavailable)?;
    if !(200..300).contains(&status) {
        return Err(FeedError::Unavailable(anyhow::anyhow!(
            "update manifest returned HTTP {status}"
        )));
    }
    evaluate_update_manifest(&body, current, public_key).map_err(FeedError::Security)
}

async fn fetch_from_github_api(
    client: &HttpDownloaderClient,
    endpoints: &UpdateEndpoints,
    public_key: &[u8; 32],
    current: &str,
    user_agent: &str,
) -> anyhow::Result<Option<UpdateInfo>> {
    let (status, body) = get_text(
        client,
        &endpoints.api_url,
        "application/vnd.github+json",
        user_agent,
    )
    .await?;
    if status == 404 {
        return Ok(None);
    }
    if !(200..300).contains(&status) {
        anyhow::bail!("GitHub release API returned HTTP {status}");
    }
    let release: GithubRelease = serde_json::from_str(&body)?;
    let mut info = match evaluate_release(release, current) {
        Some(info) => info,
        None => return Ok(None),
    };

    let release: GithubRelease = serde_json::from_str(&body)?;
    let Some(installer) = select_installer_asset(&release.assets) else {
        return Ok(Some(info));
    };
    let (Some(sums_asset), Some(sig_asset)) = (
        find_asset(&release.assets, "SHA256SUMS"),
        find_asset(&release.assets, "SHA256SUMS.sig"),
    ) else {
        anyhow::bail!(
            "release v{} is missing signed SHA256SUMS assets",
            info.version
        );
    };
    let sums = fetch_text(client, &sums_asset.browser_download_url, user_agent).await?;
    let sig = fetch_text(client, &sig_asset.browser_download_url, user_agent).await?;
    verify_signed_sums(&info.version, &sums, &sig, public_key)?;
    let hashes = parse_sha256sums(&sums)?;
    let hash = hashes.get(&installer.name).cloned().ok_or_else(|| {
        anyhow::anyhow!("installer {} is missing from SHA256SUMS", installer.name)
    })?;
    info.sha256 = Some(hash);
    Ok(Some(info))
}

async fn fetch_text(
    client: &HttpDownloaderClient,
    url: &str,
    user_agent: &str,
) -> anyhow::Result<String> {
    let (status, body) = get_text(client, url, "*/*", user_agent).await?;
    if !(200..300).contains(&status) {
        anyhow::bail!("update asset request returned HTTP {status}");
    }
    Ok(body)
}

/// Queries the signed manifest first and falls back to the GitHub API with signed SHA256SUMS.
pub async fn fetch_latest_update_with(
    client: &HttpDownloaderClient,
    endpoints: &UpdateEndpoints,
    public_key: &[u8; 32],
    current: &str,
    user_agent: &str,
) -> anyhow::Result<Option<UpdateInfo>> {
    match fetch_from_manifest(client, endpoints, public_key, current, user_agent).await {
        Ok(info) => Ok(info),
        Err(FeedError::Unavailable(err)) => {
            tracing::warn!(
                "signed update manifest unavailable ({err}); falling back to GitHub API"
            );
            fetch_from_github_api(client, endpoints, public_key, current, user_agent).await
        }
        Err(FeedError::Security(err)) => Err(err),
    }
}

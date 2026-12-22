use crate::error::{CoreError, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use url::Url;

/// Validates that a URL is well-formed HTTP/HTTPS.
pub fn validate_http_url(link: &str) -> Result<Url> {
    let url = Url::parse(link).map_err(|e| CoreError::InvalidUrl(format!("{link}: {e}")))?;
    match url.scheme() {
        "http" | "https" => {
            if url.host_str().is_none() {
                return Err(CoreError::InvalidUrl(format!("missing host in {link}")));
            }
            Ok(url)
        }
        other => Err(CoreError::InvalidUrl(format!(
            "unsupported URL scheme '{other}' in {link}"
        ))),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct HttpDownloadCredentials {
    pub link: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headers: Option<HashMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "downloadPage"
    )]
    pub download_page: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "userAgent")]
    pub user_agent: Option<String>,
}

impl HttpDownloadCredentials {
    pub fn new(link: impl Into<String>) -> Self {
        Self {
            link: link.into(),
            ..Default::default()
        }
    }

    pub fn validate(&self) -> Result<()> {
        validate_http_url(&self.link)?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct HlsDownloadCredentials {
    pub link: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headers: Option<HashMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "downloadPage"
    )]
    pub download_page: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "userAgent")]
    pub user_agent: Option<String>,
}

impl HlsDownloadCredentials {
    pub fn new(link: impl Into<String>) -> Self {
        Self {
            link: link.into(),
            ..Default::default()
        }
    }

    pub fn validate(&self) -> Result<()> {
        validate_http_url(&self.link)?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum DownloadCredentials {
    #[serde(rename = "http")]
    Http(HttpDownloadCredentials),
    #[serde(rename = "hls")]
    Hls(HlsDownloadCredentials),
}

macro_rules! delegate_cred {
    ($self:expr, |$c:ident| $body:expr) => {
        match $self {
            Self::Http($c) => $body,
            Self::Hls($c) => $body,
        }
    };
}

impl DownloadCredentials {
    pub fn link(&self) -> &str {
        delegate_cred!(self, |c| &c.link)
    }

    pub fn headers(&self) -> Option<&HashMap<String, String>> {
        delegate_cred!(self, |c| c.headers.as_ref())
    }

    pub fn username(&self) -> Option<&str> {
        delegate_cred!(self, |c| c.username.as_deref())
    }

    pub fn password(&self) -> Option<&str> {
        delegate_cred!(self, |c| c.password.as_deref())
    }

    pub fn download_page(&self) -> Option<&str> {
        delegate_cred!(self, |c| c.download_page.as_deref())
    }

    pub fn user_agent(&self) -> Option<&str> {
        delegate_cred!(self, |c| c.user_agent.as_deref())
    }

    pub fn validate(&self) -> Result<()> {
        delegate_cred!(self, |c| c.validate())
    }
}

impl From<HttpDownloadCredentials> for DownloadCredentials {
    fn from(value: HttpDownloadCredentials) -> Self {
        Self::Http(value)
    }
}

impl From<HlsDownloadCredentials> for DownloadCredentials {
    fn from(value: HlsDownloadCredentials) -> Self {
        Self::Hls(value)
    }
}

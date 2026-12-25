//! Pure-Rust M3U8 / HLS master and media playlist parser.
//!
//! Mirrors Kotlin `HLSResponseInfo.kt` with added support for master playlist
//! parsing (variant selection by highest bandwidth), `#EXT-X-MAP`,
//! `#EXT-X-BYTERANGE`, `#EXT-X-KEY` encryption detection, and relative URL
//! resolution.

use url::Url;

/// Parsed HLS playlist (either a master playlist of variants or a media playlist of segments).
#[derive(Debug, Clone, PartialEq)]
pub enum HlsPlaylist {
    Master(MasterPlaylist),
    Media(MediaPlaylist),
}

/// Master playlist containing variant streams (`#EXT-X-STREAM-INF`).
#[derive(Debug, Clone, PartialEq)]
pub struct MasterPlaylist {
    pub variants: Vec<VariantStream>,
}

impl MasterPlaylist {
    /// Select the variant stream with the highest effective bandwidth.
    /// Returns `None` if there are no variants.
    pub fn best_variant(&self) -> Option<&VariantStream> {
        self.variants
            .iter()
            .max_by_key(|v| (v.bandwidth, v.average_bandwidth.unwrap_or(0)))
    }
}

/// A single variant stream entry inside a master playlist.
#[derive(Debug, Clone, PartialEq)]
pub struct VariantStream {
    pub uri: String,
    pub bandwidth: u64,
    pub average_bandwidth: Option<u64>,
    pub resolution: Option<(u32, u32)>,
    pub codecs: Option<String>,
}

/// Media playlist containing downloadable media segments.
#[derive(Debug, Clone, PartialEq)]
pub struct MediaPlaylist {
    pub media_sequence: u64,
    pub target_duration: Option<f64>,
    pub end_list: bool,
    pub init_map: Option<InitMap>,
    pub segments: Vec<PlaylistSegment>,
    pub encryption_keys: Vec<EncryptionKey>,
}

impl MediaPlaylist {
    /// Total duration of all segments in seconds.
    pub fn total_duration(&self) -> f64 {
        self.segments.iter().map(|s| s.duration).sum()
    }

    /// Returns `true` if any encryption key with a method other than `NONE` applies.
    pub fn is_encrypted(&self) -> bool {
        self.encryption_keys
            .iter()
            .any(|k| !k.method.eq_ignore_ascii_case("NONE"))
            || self.segments.iter().any(|s| {
                s.key
                    .as_ref()
                    .is_some_and(|k| !k.method.eq_ignore_ascii_case("NONE"))
            })
    }

    /// Returns the first non-NONE encryption method found, if any.
    pub fn first_encryption_method(&self) -> Option<&str> {
        self.encryption_keys
            .iter()
            .find(|k| !k.method.eq_ignore_ascii_case("NONE"))
            .map(|k| k.method.as_str())
            .or_else(|| {
                self.segments
                    .iter()
                    .filter_map(|s| s.key.as_ref())
                    .find(|k| !k.method.eq_ignore_ascii_case("NONE"))
                    .map(|k| k.method.as_str())
            })
    }
}

/// Optional byte range (`length@offset`) from `#EXT-X-BYTERANGE` or `#EXT-X-MAP`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteRange {
    pub length: u64,
    pub offset: Option<u64>,
}

/// Media initialization section from `#EXT-X-MAP`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InitMap {
    pub uri: String,
    pub byte_range: Option<ByteRange>,
}

/// Encryption key info from `#EXT-X-KEY`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncryptionKey {
    pub method: String,
    pub uri: Option<String>,
    pub iv: Option<String>,
}

/// Single media segment parsed from `#EXTINF` + URI line.
#[derive(Debug, Clone, PartialEq)]
pub struct PlaylistSegment {
    pub index: u64,
    pub uri: String,
    pub duration: f64,
    pub title: Option<String>,
    pub byte_range: Option<ByteRange>,
    pub key: Option<EncryptionKey>,
    pub map: Option<InitMap>,
}

/// Error returned when parsing an invalid M3U8 playlist.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum M3u8ParseError {
    #[error("playlist is missing #EXTM3U header")]
    MissingHeader,
    #[error("invalid attribute syntax in line: {0}")]
    InvalidLine(String),
    #[error("master playlist has no variants")]
    EmptyMasterPlaylist,
    #[error("media playlist has no segments")]
    EmptyMediaPlaylist,
}

/// Resolve a possibly-relative URI against a base playlist URL.
pub fn resolve_hls_url(base_url: &str, reference: &str) -> Result<String, url::ParseError> {
    if let Ok(abs) = Url::parse(reference) {
        return Ok(abs.to_string());
    }
    let base = Url::parse(base_url)?;
    base.join(reference).map(|u| u.to_string())
}

/// Check if an HTTP `Content-Type` header is HLS-compatible.
pub fn is_hls_content_type(content_type: &str) -> bool {
    let media_type = content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    matches!(
        media_type.as_str(),
        "application/x-mpegurl"
            | "application/vnd.apple.mpegurl"
            | "audio/mpegurl"
            | "audio/x-mpegurl"
    )
}

/// Parse an M3U8 document into either a [`MasterPlaylist`] or [`MediaPlaylist`].
pub fn parse_m3u8(content: &str) -> Result<HlsPlaylist, M3u8ParseError> {
    let trimmed = content.trim_start_matches('\u{feff}');
    let mut lines = trimmed.lines().map(str::trim).filter(|l| !l.is_empty());

    let first = lines.next().ok_or(M3u8ParseError::MissingHeader)?;
    if first != "#EXTM3U" {
        return Err(M3u8ParseError::MissingHeader);
    }

    let collected: Vec<&str> = lines.collect();
    let is_master = collected
        .iter()
        .any(|l| l.starts_with("#EXT-X-STREAM-INF:"));

    if is_master {
        parse_master_playlist(&collected).map(HlsPlaylist::Master)
    } else {
        parse_media_playlist(&collected).map(HlsPlaylist::Media)
    }
}

fn parse_master_playlist(lines: &[&str]) -> Result<MasterPlaylist, M3u8ParseError> {
    let mut variants = Vec::new();
    let mut pending_inf: Option<&str> = None;

    for line in lines {
        if let Some(rest) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            pending_inf = Some(rest);
        } else if line.starts_with('#') {
            continue;
        } else if let Some(attrs_str) = pending_inf.take() {
            let attrs = parse_attribute_list(attrs_str);
            let bandwidth = attrs
                .get("BANDWIDTH")
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0);
            let average_bandwidth = attrs
                .get("AVERAGE-BANDWIDTH")
                .and_then(|v| v.parse::<u64>().ok());
            let resolution = attrs.get("RESOLUTION").and_then(|v| {
                let (w, h) = v.split_once('x').or_else(|| v.split_once('X'))?;
                Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?))
            });
            let codecs = attrs.get("CODECS").map(|s| s.to_string());
            variants.push(VariantStream {
                uri: (*line).to_string(),
                bandwidth,
                average_bandwidth,
                resolution,
                codecs,
            });
        }
    }

    if variants.is_empty() {
        return Err(M3u8ParseError::EmptyMasterPlaylist);
    }

    Ok(MasterPlaylist { variants })
}

fn parse_media_playlist(lines: &[&str]) -> Result<MediaPlaylist, M3u8ParseError> {
    let mut media_sequence: u64 = 0;
    let mut target_duration: Option<f64> = None;
    let mut end_list = false;
    let mut current_key: Option<EncryptionKey> = None;
    let mut current_map: Option<InitMap> = None;
    let mut first_map: Option<InitMap> = None;
    let mut all_keys: Vec<EncryptionKey> = Vec::new();

    let mut pending_duration: Option<f64> = None;
    let mut pending_title: Option<String> = None;
    let mut pending_byte_range: Option<ByteRange> = None;
    let mut last_byte_range_end: u64 = 0;
    let mut segments: Vec<PlaylistSegment> = Vec::new();

    for line in lines {
        if let Some(val) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            media_sequence = val.trim().parse::<u64>().unwrap_or(0);
        } else if let Some(val) = line.strip_prefix("#EXT-X-TARGETDURATION:") {
            target_duration = val.trim().parse::<f64>().ok();
        } else if *line == "#EXT-X-ENDLIST" {
            end_list = true;
        } else if let Some(rest) = line.strip_prefix("#EXT-X-KEY:") {
            let attrs = parse_attribute_list(rest);
            let method = attrs
                .get("METHOD")
                .map(|s| s.to_string())
                .unwrap_or_else(|| "NONE".to_string());
            let key = EncryptionKey {
                method,
                uri: attrs.get("URI").map(|s| s.to_string()),
                iv: attrs.get("IV").map(|s| s.to_string()),
            };
            all_keys.push(key.clone());
            current_key = if key.method.eq_ignore_ascii_case("NONE") {
                None
            } else {
                Some(key)
            };
        } else if let Some(rest) = line.strip_prefix("#EXT-X-MAP:") {
            let attrs = parse_attribute_list(rest);
            if let Some(uri) = attrs.get("URI") {
                let byte_range = attrs.get("BYTERANGE").and_then(|s| parse_byte_range(s));
                let map = InitMap {
                    uri: uri.to_string(),
                    byte_range,
                };
                if first_map.is_none() {
                    first_map = Some(map.clone());
                }
                current_map = Some(map);
            }
        } else if let Some(rest) = line.strip_prefix("#EXT-X-BYTERANGE:") {
            if let Some(mut br) = parse_byte_range(rest.trim()) {
                if br.offset.is_none() {
                    br.offset = Some(last_byte_range_end);
                }
                last_byte_range_end = br.offset.unwrap_or(0) + br.length;
                pending_byte_range = Some(br);
            }
        } else if let Some(rest) = line.strip_prefix("#EXTINF:") {
            let (dur_str, title_str) = match rest.split_once(',') {
                Some((d, t)) => (d.trim(), Some(t.trim()).filter(|s| !s.is_empty())),
                None => (rest.trim(), None),
            };
            pending_duration = Some(dur_str.parse::<f64>().unwrap_or(0.0));
            pending_title = title_str.map(ToString::to_string);
        } else if line.starts_with('#') {
            continue;
        } else if let Some(duration) = pending_duration.take() {
            let index = media_sequence + segments.len() as u64;
            segments.push(PlaylistSegment {
                index,
                uri: (*line).to_string(),
                duration,
                title: pending_title.take(),
                byte_range: pending_byte_range.take(),
                key: current_key.clone(),
                map: current_map.clone(),
            });
        }
    }

    if segments.is_empty() {
        return Err(M3u8ParseError::EmptyMediaPlaylist);
    }

    Ok(MediaPlaylist {
        media_sequence,
        target_duration,
        end_list,
        init_map: first_map,
        segments,
        encryption_keys: all_keys,
    })
}

fn parse_byte_range(s: &str) -> Option<ByteRange> {
    if let Some((len_s, off_s)) = s.split_once('@') {
        Some(ByteRange {
            length: len_s.trim().parse::<u64>().ok()?,
            offset: Some(off_s.trim().parse::<u64>().ok()?),
        })
    } else {
        Some(ByteRange {
            length: s.trim().parse::<u64>().ok()?,
            offset: None,
        })
    }
}

/// Parse an HLS attribute list (`KEY=VALUE,KEY2="quoted,value"`).
fn parse_attribute_list(input: &str) -> std::collections::HashMap<String, String> {
    let mut map = std::collections::HashMap::new();
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        // Skip whitespace and leading commas
        while i < chars.len() && (chars[i].is_whitespace() || chars[i] == ',') {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }

        // Read key up to '='
        let key_start = i;
        while i < chars.len() && chars[i] != '=' && chars[i] != ',' {
            i += 1;
        }
        let key: String = chars[key_start..i].iter().collect();
        let key = key.trim().to_ascii_uppercase();
        if i >= chars.len() || chars[i] != '=' {
            continue;
        }
        i += 1; // skip '='

        // Read value (either quoted string or unquoted token)
        let value = if i < chars.len() && chars[i] == '"' {
            i += 1; // skip opening quote
            let mut val = String::new();
            while i < chars.len() && chars[i] != '"' {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    i += 1;
                }
                val.push(chars[i]);
                i += 1;
            }
            if i < chars.len() && chars[i] == '"' {
                i += 1; // skip closing quote
            }
            val
        } else {
            let val_start = i;
            while i < chars.len() && chars[i] != ',' {
                i += 1;
            }
            chars[val_start..i]
                .iter()
                .collect::<String>()
                .trim()
                .to_string()
        };

        if !key.is_empty() {
            map.insert(key, value);
        }
    }

    map
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_master_playlist_and_pick_best_variant() {
        let m3u8 = "\
#EXTM3U
#EXT-X-VERSION:3
#EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360,CODECS=\"avc1.4d401e,mp4a.40.2\"
low/index.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=5000000,AVERAGE-BANDWIDTH=4200000,RESOLUTION=1920x1080
high/index.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=2000000,RESOLUTION=1280x720
mid/index.m3u8
";
        let parsed = parse_m3u8(m3u8).unwrap();
        let HlsPlaylist::Master(master) = parsed else {
            panic!("expected master playlist");
        };
        assert_eq!(master.variants.len(), 3);
        let best = master.best_variant().unwrap();
        assert_eq!(best.uri, "high/index.m3u8");
        assert_eq!(best.bandwidth, 5_000_000);
        assert_eq!(best.resolution, Some((1920, 1080)));
    }

    #[test]
    fn parse_media_playlist_with_map_and_sequence() {
        let m3u8 = "\u{feff}#EXTM3U
#EXT-X-VERSION:7
#EXT-X-TARGETDURATION:6
#EXT-X-MEDIA-SEQUENCE:10
#EXT-X-MAP:URI=\"init.mp4\",BYTERANGE=\"720@0\"
#EXTINF:5.5,first segment
seg10.ts
#EXTINF:6.0,
seg11.ts
#EXT-X-ENDLIST
";
        let parsed = parse_m3u8(m3u8).unwrap();
        let HlsPlaylist::Media(media) = parsed else {
            panic!("expected media playlist");
        };
        assert_eq!(media.media_sequence, 10);
        assert_eq!(media.target_duration, Some(6.0));
        assert!(media.end_list);
        assert!(!media.is_encrypted());
        assert_eq!(media.init_map.as_ref().unwrap().uri, "init.mp4");
        assert_eq!(
            media.init_map.as_ref().unwrap().byte_range,
            Some(ByteRange {
                length: 720,
                offset: Some(0)
            })
        );
        assert_eq!(media.segments.len(), 2);
        assert_eq!(media.segments[0].index, 10);
        assert_eq!(media.segments[0].uri, "seg10.ts");
        assert_eq!(media.segments[0].title.as_deref(), Some("first segment"));
        assert_eq!(media.segments[1].index, 11);
        assert!((media.total_duration() - 11.5).abs() < 1e-6);
    }

    #[test]
    fn detect_aes128_encryption() {
        let m3u8 = "\
#EXTM3U
#EXT-X-TARGETDURATION:10
#EXT-X-KEY:METHOD=AES-128,URI=\"https://example.com/key.bin\",IV=0x00000000000000000000000000000001
#EXTINF:10.0,
enc0.ts
#EXT-X-ENDLIST
";
        let HlsPlaylist::Media(media) = parse_m3u8(m3u8).unwrap() else {
            panic!("expected media");
        };
        assert!(media.is_encrypted());
        assert_eq!(media.first_encryption_method(), Some("AES-128"));
    }

    #[test]
    fn resolve_relative_and_absolute_urls() {
        assert_eq!(
            resolve_hls_url("http://127.0.0.1:8080/hls/master.m3u8", "high/seg0.ts").unwrap(),
            "http://127.0.0.1:8080/hls/high/seg0.ts"
        );
        assert_eq!(
            resolve_hls_url(
                "http://127.0.0.1:8080/hls/master.m3u8",
                "/abs/seg0.ts?token=abc"
            )
            .unwrap(),
            "http://127.0.0.1:8080/abs/seg0.ts?token=abc"
        );
        assert_eq!(
            resolve_hls_url(
                "http://127.0.0.1:8080/hls/master.m3u8",
                "https://cdn.example.com/seg0.ts"
            )
            .unwrap(),
            "https://cdn.example.com/seg0.ts"
        );
    }

    #[test]
    fn parse_byterange_implicit_offset() {
        let m3u8 = "\
#EXTM3U
#EXT-X-TARGETDURATION:4
#EXTINF:4.0,
#EXT-X-BYTERANGE:100@0
video.mp4
#EXTINF:4.0,
#EXT-X-BYTERANGE:200
video.mp4
#EXT-X-ENDLIST
";
        let HlsPlaylist::Media(media) = parse_m3u8(m3u8).unwrap() else {
            panic!("expected media");
        };
        assert_eq!(
            media.segments[0].byte_range,
            Some(ByteRange {
                length: 100,
                offset: Some(0)
            })
        );
        assert_eq!(
            media.segments[1].byte_range,
            Some(ByteRange {
                length: 200,
                offset: Some(100)
            })
        );
    }
}

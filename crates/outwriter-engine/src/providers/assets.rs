use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::EngineError;
use crate::secrets::Vault;
use crate::visuals::RenderedVisual;

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetUploadRequest {
    pub object_key: String,
    pub bytes: Vec<u8>,
    pub content_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredAsset {
    pub object_key: String,
    pub public_url: String,
    pub local_path: Option<PathBuf>,
    pub content_type: String,
    pub size_bytes: usize,
}

#[async_trait]
pub trait AssetStore: Send + Sync {
    async fn put_asset(&self, req: AssetUploadRequest) -> Result<StoredAsset, EngineError>;

    async fn put_visual_webp(
        &self,
        object_key: &str,
        visual: &RenderedVisual,
    ) -> Result<StoredAsset, EngineError> {
        self.put_asset(AssetUploadRequest {
            object_key: object_key.to_string(),
            bytes: visual.webp_bytes.clone(),
            content_type: "image/webp".to_string(),
        })
        .await
    }
}

/// Validates that `url` uses `https://` on a public host and rejects localhost, `.local`/`.internal`
/// names, and private/loopback/link-local/CGNAT/unspecified/IPv4-mapped SSRF IP addresses.
pub fn validate_public_https_url(url: &str) -> Result<(), EngineError> {
    let trimmed = url.trim();
    let parsed = url::Url::parse(trimmed).map_err(|e| {
        EngineError::Validation(format!("invalid asset URL {trimmed:?}: {e}"))
    })?;

    if parsed.scheme() != "https" {
        return Err(EngineError::Validation(format!(
            "asset URL must use https:// scheme, got {}://",
            parsed.scheme()
        )));
    }

    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(EngineError::Validation(
            "asset URL must not contain embedded user credentials".to_string(),
        ));
    }

    let host = parsed.host().ok_or_else(|| {
        EngineError::Validation("asset URL is missing a valid host".to_string())
    })?;

    match host {
        url::Host::Domain(raw_domain) => {
            let domain = raw_domain.trim_end_matches('.').to_ascii_lowercase();
            if domain.is_empty() {
                return Err(EngineError::Validation(
                    "asset URL domain cannot be empty".to_string(),
                ));
            }
            if domain == "localhost"
                || domain.ends_with(".localhost")
                || domain.ends_with(".local")
                || domain.ends_with(".internal")
                || domain.ends_with(".home.arpa")
                || domain.ends_with(".localdomain")
            {
                return Err(EngineError::Validation(format!(
                    "SSRF protection blocked internal/local hostname: {domain}"
                )));
            }
            if !domain.contains('.') {
                return Err(EngineError::Validation(format!(
                    "SSRF protection blocked single-label hostname: {domain}"
                )));
            }
            if let Ok(ip4) = domain.parse::<Ipv4Addr>() {
                validate_public_ipv4(ip4)?;
            } else if let Ok(ip6) = domain.parse::<Ipv6Addr>() {
                validate_public_ipv6(ip6)?;
            }
        }
        url::Host::Ipv4(ip4) => validate_public_ipv4(ip4)?,
        url::Host::Ipv6(ip6) => validate_public_ipv6(ip6)?,
    }

    Ok(())
}

fn validate_public_ipv4(ip: Ipv4Addr) -> Result<(), EngineError> {
    let octets = ip.octets();
    let is_cgnat = octets[0] == 100 && (64..=127).contains(&octets[1]);
    let is_benchmark = octets[0] == 198 && (18..=19).contains(&octets[1]);
    let is_ietf_protocol = octets[0] == 192 && octets[1] == 0 && octets[2] == 0;
    let is_reserved = octets[0] >= 240;

    if ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || octets[0] == 0
        || is_cgnat
        || is_benchmark
        || is_ietf_protocol
        || is_reserved
    {
        return Err(EngineError::Validation(format!(
            "SSRF protection blocked non-public IPv4 address: {ip}"
        )));
    }
    Ok(())
}

fn validate_public_ipv6(ip: Ipv6Addr) -> Result<(), EngineError> {
    if let Some(mapped_v4) = ip.to_ipv4_mapped() {
        return validate_public_ipv4(mapped_v4);
    }
    if let Some(compat_v4) = ip.to_ipv4() {
        return validate_public_ipv4(compat_v4);
    }

    let segs = ip.segments();
    let is_unique_local = (segs[0] & 0xfe00) == 0xfc00; // fc00::/7
    let is_link_local = (segs[0] & 0xffc0) == 0xfe80; // fe80::/10
    let is_doc = segs[0] == 0x2001 && segs[1] == 0x0db8; // 2001:db8::/32
    let is_discard = segs[0] == 0x0100 && segs[1] == 0 && segs[2] == 0 && segs[3] == 0;

    if ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || is_unique_local
        || is_link_local
        || is_doc
        || is_discard
    {
        return Err(EngineError::Validation(format!(
            "SSRF protection blocked non-public IPv6 address: {ip}"
        )));
    }
    Ok(())
}

fn normalize_relative_object_key(raw_key: &str) -> Result<String, EngineError> {
    let trimmed = raw_key.trim().trim_start_matches('/');
    if trimmed.is_empty() {
        return Err(EngineError::Validation(
            "asset object_key must not be empty".to_string(),
        ));
    }
    if trimmed.contains('\\') || trimmed.contains('\0') {
        return Err(EngineError::Validation(format!(
            "asset object_key contains invalid path separator or NUL: {raw_key:?}"
        )));
    }

    let mut clean_segments = Vec::new();
    for comp in Path::new(trimmed).components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_str().ok_or_else(|| {
                    EngineError::Validation("asset object_key must be valid UTF-8".to_string())
                })?;
                if s.is_empty() || s == "." || s == ".." {
                    return Err(EngineError::Validation(format!(
                        "unsafe path segment in object_key: {raw_key:?}"
                    )));
                }
                clean_segments.push(s);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(EngineError::Validation(format!(
                    "path traversal rejected in asset object_key: {raw_key:?}"
                )));
            }
        }
    }

    if clean_segments.is_empty() {
        return Err(EngineError::Validation(
            "asset object_key resolved to empty path".to_string(),
        ));
    }

    Ok(clean_segments.join("/"))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct S3AssetStoreConfig {
    pub endpoint_url: String,
    pub bucket: String,
    #[serde(default = "default_s3_region")]
    pub region: String,
    pub public_base_url: String,
    pub key_prefix: Option<String>,
    pub secret_ref: Option<String>,
}

fn default_s3_region() -> String {
    "auto".to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct S3Credentials {
    pub access_key_id: String,
    pub secret_access_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedS3Headers {
    pub host: String,
    pub amz_date: String,
    pub content_sha256: String,
    pub authorization: String,
}

fn sigv4_uri_encode_byte(byte: u8, out: &mut String) {
    if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
        out.push(byte as char);
    } else {
        out.push_str(&format!("%{byte:02X}"));
    }
}

fn sigv4_encode_path(path: &str) -> String {
    if path.is_empty() {
        return "/".to_string();
    }
    let mut out = String::with_capacity(path.len());
    for byte in path.bytes() {
        if byte == b'/' {
            out.push('/');
        } else {
            sigv4_uri_encode_byte(byte, &mut out);
        }
    }
    out
}

fn percent_decode_segment(segment: &str) -> Vec<u8> {
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut idx = 0;
    while idx < bytes.len() {
        if bytes[idx] == b'%'
            && idx + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (
                (bytes[idx + 1] as char).to_digit(16),
                (bytes[idx + 2] as char).to_digit(16),
            )
        {
            out.push(((hi << 4) | lo) as u8);
            idx += 3;
        } else {
            out.push(bytes[idx]);
            idx += 1;
        }
    }
    out
}

fn sigv4_canonical_uri_from_url_path(url_path: &str) -> String {
    if url_path.is_empty() {
        return "/".to_string();
    }
    let mut out = String::with_capacity(url_path.len());
    for (idx, seg) in url_path.split('/').enumerate() {
        if idx > 0 {
            out.push('/');
        }
        for byte in percent_decode_segment(seg) {
            sigv4_uri_encode_byte(byte, &mut out);
        }
    }
    out
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC accepts keys of any length");
    mac.update(data);
    let bytes = mac.finalize().into_bytes();
    let mut arr = [0_u8; 32];
    arr.copy_from_slice(&bytes);
    arr
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

pub fn sign_s3_put_request(
    put_url: &url::Url,
    region: &str,
    credentials: &S3Credentials,
    content_type: &str,
    payload: &[u8],
    now: DateTime<Utc>,
) -> SignedS3Headers {
    let host_only = put_url.host_str().unwrap_or_default();
    let host = match put_url.port() {
        Some(port) => format!("{host_only}:{port}"),
        None => host_only.to_string(),
    };

    let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
    let date_stamp = now.format("%Y%m%d").to_string();
    let content_sha256 = hex_lower(&Sha256::digest(payload));

    let canonical_uri = sigv4_canonical_uri_from_url_path(put_url.path());
    let canonical_query = "";
    let clean_ct = content_type.trim();
    let signed_headers = "content-type;host;x-amz-content-sha256;x-amz-date";
    let canonical_headers = format!(
        "content-type:{clean_ct}\nhost:{host}\nx-amz-content-sha256:{content_sha256}\nx-amz-date:{amz_date}\n"
    );

    let canonical_request = format!(
        "PUT\n{canonical_uri}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{content_sha256}"
    );
    let canonical_request_hash = hex_lower(&Sha256::digest(canonical_request.as_bytes()));

    let effective_region = if region.trim().is_empty() {
        "auto"
    } else {
        region.trim()
    };
    let credential_scope = format!("{date_stamp}/{effective_region}/s3/aws4_request");
    let string_to_sign =
        format!("AWS4-HMAC-SHA256\n{amz_date}\n{credential_scope}\n{canonical_request_hash}");

    let k_secret = format!("AWS4{}", credentials.secret_access_key);
    let k_date = hmac_sha256(k_secret.as_bytes(), date_stamp.as_bytes());
    let k_region = hmac_sha256(&k_date, effective_region.as_bytes());
    let k_service = hmac_sha256(&k_region, b"s3");
    let k_signing = hmac_sha256(&k_service, b"aws4_request");
    let signature = hex_lower(&hmac_sha256(&k_signing, string_to_sign.as_bytes()));

    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature}",
        credentials.access_key_id
    );

    SignedS3Headers {
        host,
        amz_date,
        content_sha256,
        authorization,
    }
}

#[derive(Clone)]
pub struct S3CompatibleAssetStore {
    config: S3AssetStoreConfig,
    credentials: S3Credentials,
    client: reqwest::Client,
}

impl S3CompatibleAssetStore {
    pub fn new(
        config: S3AssetStoreConfig,
        credentials: S3Credentials,
    ) -> Result<Self, EngineError> {
        validate_public_https_url(&config.public_base_url)?;
        if config.bucket.trim().is_empty() {
            return Err(EngineError::Validation(
                "S3 bucket name must not be empty".to_string(),
            ));
        }
        url::Url::parse(config.endpoint_url.trim()).map_err(|e| {
            EngineError::Validation(format!("invalid S3 endpoint_url: {e}"))
        })?;
        if credentials.access_key_id.trim().is_empty()
            || credentials.secret_access_key.trim().is_empty()
        {
            return Err(EngineError::Validation(
                "S3 credentials must include non-empty access_key_id and secret_access_key"
                    .to_string(),
            ));
        }

        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(60))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());

        Ok(Self {
            config,
            credentials,
            client,
        })
    }

    pub fn from_vault(config: S3AssetStoreConfig, vault: &Vault) -> Result<Self, EngineError> {
        let secret_key = config.secret_ref.as_deref().ok_or_else(|| {
            EngineError::Validation(
                "S3AssetStoreConfig missing secret_ref for Vault credentials".to_string(),
            )
        })?;
        let raw_json = vault.get_secret(secret_key)?.ok_or_else(|| {
            EngineError::NotFound(format!("S3 credentials not found in Vault for {secret_key}"))
        })?;
        let creds: S3Credentials = serde_json::from_str(&raw_json).map_err(|e| {
            EngineError::Validation(format!("invalid S3 credentials JSON in Vault: {e}"))
        })?;
        Self::new(config, creds)
    }

    pub fn with_client(mut self, client: reqwest::Client) -> Self {
        self.client = client;
        self
    }

    pub fn config(&self) -> &S3AssetStoreConfig {
        &self.config
    }
}

#[async_trait]
impl AssetStore for S3CompatibleAssetStore {
    async fn put_asset(&self, req: AssetUploadRequest) -> Result<StoredAsset, EngineError> {
        let clean_rel_key = normalize_relative_object_key(&req.object_key)?;
        let full_object_key = match self.config.key_prefix.as_deref() {
            Some(prefix) if !prefix.trim().trim_matches('/').is_empty() => {
                let clean_prefix = normalize_relative_object_key(prefix)?;
                format!("{clean_prefix}/{clean_rel_key}")
            }
            _ => clean_rel_key,
        };

        let encoded_object_path = sigv4_encode_path(&full_object_key);
        let endpoint = self.config.endpoint_url.trim().trim_end_matches('/');
        let bucket = self.config.bucket.trim().trim_matches('/');
        let put_url_str = format!("{endpoint}/{bucket}/{encoded_object_path}");
        let put_url = url::Url::parse(&put_url_str).map_err(|e| {
            EngineError::Validation(format!("failed building S3 PUT URL: {e}"))
        })?;

        let public_url = format!(
            "{}/{encoded_object_path}",
            self.config.public_base_url.trim().trim_end_matches('/')
        );
        validate_public_https_url(&public_url)?;

        let content_type = if req.content_type.trim().is_empty() {
            "application/octet-stream"
        } else {
            req.content_type.trim()
        };

        let signed = sign_s3_put_request(
            &put_url,
            &self.config.region,
            &self.credentials,
            content_type,
            &req.bytes,
            Utc::now(),
        );

        let size_bytes = req.bytes.len();
        let resp = self
            .client
            .put(put_url)
            .header("Host", signed.host)
            .header("Content-Type", content_type)
            .header("x-amz-content-sha256", signed.content_sha256)
            .header("x-amz-date", signed.amz_date)
            .header("Authorization", signed.authorization)
            .body(req.bytes)
            .send()
            .await
            .map_err(|e| EngineError::External(format!("S3 PUT request failed: {e}")))?;

        let status = resp.status();
        if !status.is_success() {
            let body_snippet = resp.text().await.unwrap_or_default();
            return Err(EngineError::External(format!(
                "S3 PUT returned HTTP {status}: {body_snippet}"
            )));
        }

        Ok(StoredAsset {
            object_key: full_object_key,
            public_url,
            local_path: None,
            content_type: content_type.to_string(),
            size_bytes,
        })
    }
}

#[derive(Debug, Clone)]
pub struct LocalAssetStore {
    base_dir: PathBuf,
    url_prefix: String,
}

impl LocalAssetStore {
    pub fn new(base_dir: impl AsRef<Path>, url_prefix: impl Into<String>) -> Self {
        Self {
            base_dir: base_dir.as_ref().to_path_buf(),
            url_prefix: url_prefix.into(),
        }
    }

    pub fn base_dir(&self) -> &Path {
        &self.base_dir
    }
}

#[async_trait]
impl AssetStore for LocalAssetStore {
    async fn put_asset(&self, req: AssetUploadRequest) -> Result<StoredAsset, EngineError> {
        let clean_key = normalize_relative_object_key(&req.object_key)?;
        let mut target_path = self.base_dir.clone();
        for seg in clean_key.split('/') {
            target_path.push(seg);
        }

        let target_dir = target_path.parent().unwrap_or(self.base_dir.as_path());
        tokio::fs::create_dir_all(target_dir).await?;

        let size_bytes = req.bytes.len();
        let filename = target_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("asset");
        let tmp_path =
            target_dir.join(format!(".{filename}.{}.part", crate::models::new_uuid_v7()));
        if let Err(err) = tokio::fs::write(&tmp_path, &req.bytes).await {
            let _ = tokio::fs::remove_file(&tmp_path).await;
            return Err(EngineError::Io(err));
        }
        if let Err(err) = tokio::fs::rename(&tmp_path, &target_path).await {
            let _ = tokio::fs::remove_file(&tmp_path).await;
            return Err(EngineError::Io(err));
        }

        let prefix = self.url_prefix.trim().trim_end_matches('/');
        let public_url = if prefix.is_empty() {
            clean_key.clone()
        } else {
            format!("{prefix}/{clean_key}")
        };

        Ok(StoredAsset {
            object_key: clean_key,
            public_url,
            local_path: Some(target_path),
            content_type: req.content_type,
            size_bytes,
        })
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;
    use sha2::{Digest, Sha256};
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;

    #[test]
    fn ssrf_validator_rejects_http_localhost_and_private_ips() {
        assert!(validate_public_https_url("https://assets.acmeapi.example/blog/cover.webp").is_ok());
        assert!(validate_public_https_url("https://cdn.northstar.example/images/diagram-2x.png").is_ok());
        assert!(validate_public_https_url("https://8.8.8.8/public-ip-asset.webp").is_ok());

        for bad in [
            "http://assets.acmeapi.example/a.webp",
            "file:///etc/passwd",
            "ftp://assets.acmeapi.example/a.webp",
            "https://user:pass@assets.acmeapi.example/a.webp",
            "https://localhost/a.webp",
            "https://api.localhost/a.webp",
            "https://nas.local/a.webp",
            "https://service.internal/a.webp",
            "https://metadata.google.internal/computeMetadata/v1/",
            "https://intranet-host/a.webp",
            "https://127.0.0.1/a.webp",
            "https://127.0.0.53:8443/a.webp",
            "https://10.0.0.1/a.webp",
            "https://172.16.0.1/a.webp",
            "https://172.31.255.254/a.webp",
            "https://192.168.1.5/a.webp",
            "https://169.254.169.254/a.webp",
            "https://100.64.0.1/a.webp",
            "https://100.127.255.254/a.webp",
            "https://0.0.0.0/a.webp",
            "https://255.255.255.255/a.webp",
            "https://[::1]/a.webp",
            "https://[::]/a.webp",
            "https://[fc00::1]/a.webp",
            "https://[fd12:3456:789a::1]/a.webp",
            "https://[fe80::1]/a.webp",
            "https://[::ffff:127.0.0.1]/a.webp",
            "https://[::ffff:169.254.169.254]/a.webp",
            "https://[::ffff:10.1.2.3]/a.webp",
        ] {
            assert!(
                validate_public_https_url(bad).is_err(),
                "expected rejection for {bad}"
            );
        }
    }

    #[test]
    fn s3_sigv4_signing_is_deterministic_and_rejects_non_public_base_url() {
        let bad_cfg = S3AssetStoreConfig {
            endpoint_url: "https://acc.r2.cloudflarestorage.com".into(),
            bucket: "acmeapi-assets".into(),
            region: "auto".into(),
            public_base_url: "http://127.0.0.1:9000".into(),
            key_prefix: None,
            secret_ref: None,
        };
        let creds = S3Credentials {
            access_key_id: "AKIAIOSFODNN7EXAMPLE".into(),
            secret_access_key: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".into(),
        };
        assert!(S3CompatibleAssetStore::new(bad_cfg, creds.clone()).is_err());

        let url =
            url::Url::parse("https://acc.r2.cloudflarestorage.com/acmeapi-assets/blog/cover.webp")
                .unwrap();
        let ts = Utc.with_ymd_and_hms(2026, 12, 28, 8, 0, 0).unwrap();
        let signed = sign_s3_put_request(&url, "auto", &creds, "image/webp", b"RIFFwebp", ts);
        assert_eq!(signed.host, "acc.r2.cloudflarestorage.com");
        assert_eq!(signed.amz_date, "20261228T080000Z");
        let expected_hash = format!("{:x}", Sha256::digest(b"RIFFwebp"));
        assert_eq!(signed.content_sha256, expected_hash);
        assert!(signed.authorization.starts_with(
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20261228/auto/s3/aws4_request, SignedHeaders=content-type;host;x-amz-content-sha256;x-amz-date, Signature="
        ));
    }

    #[tokio::test]
    async fn s3_sigv4_canonical_uri_single_encodes_spaces_plus_and_utf8_in_url_and_wiremock() {
        let creds = S3Credentials {
            access_key_id: "AKIAIOSFODNN7EXAMPLE".into(),
            secret_access_key: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".into(),
        };
        let ts = Utc.with_ymd_and_hms(2026, 12, 28, 8, 0, 0).unwrap();
        let payload = b"RIFFwebp-utf8";

        // `put_url` constructed from pre-encoded path segments (just like `put_asset` builds)
        let wire_path =
            "/acmeapi-blog/blog/guides/contact%20enrichment%2Bv2/caf%C3%A9%20r%C3%A9sum%C3%A9.webp";
        let put_url =
            url::Url::parse(&format!("https://acc.r2.cloudflarestorage.com{wire_path}")).unwrap();
        let signed = sign_s3_put_request(&put_url, "auto", &creds, "image/webp", payload, ts);

        // Compute independent AWS SigV4 signature over single-encoded `wire_path` (must NOT be `%2520` / `%252B` / `%25C3%25A9`)
        let payload_hash = hex_lower(&Sha256::digest(payload));
        let expected_canonical_req = format!(
            "PUT\n{wire_path}\n\ncontent-type:image/webp\nhost:acc.r2.cloudflarestorage.com\nx-amz-content-sha256:{payload_hash}\nx-amz-date:20261228T080000Z\n\ncontent-type;host;x-amz-content-sha256;x-amz-date\n{payload_hash}"
        );
        let sts = format!(
            "AWS4-HMAC-SHA256\n20261228T080000Z\n20261228/auto/s3/aws4_request\n{}",
            hex_lower(&Sha256::digest(expected_canonical_req.as_bytes()))
        );
        let k_date = hmac_sha256(
            format!("AWS4{}", creds.secret_access_key).as_bytes(),
            b"20261228",
        );
        let k_region = hmac_sha256(&k_date, b"auto");
        let k_service = hmac_sha256(&k_region, b"s3");
        let k_signing = hmac_sha256(&k_service, b"aws4_request");
        let expected_sig = hex_lower(&hmac_sha256(&k_signing, sts.as_bytes()));

        assert!(
            signed.authorization.ends_with(&format!("Signature={expected_sig}")),
            "expected single-encoded CanonicalURI signature {expected_sig}, got {}",
            signed.authorization
        );

        // Verify end-to-end wire path against wiremock with spaces, `+`, and UTF-8 characters
        let server = MockServer::start().await;
        Mock::given(method("PUT"))
            .and(path(wire_path))
            .respond_with(ResponseTemplate::new(200))
            .expect(1)
            .mount(&server)
            .await;

        let store = S3CompatibleAssetStore::new(
            S3AssetStoreConfig {
                endpoint_url: server.uri(),
                bucket: "acmeapi-blog".into(),
                region: "auto".into(),
                public_base_url: "https://assets.acmeapi.example".into(),
                key_prefix: Some("blog".into()),
                secret_ref: None,
            },
            creds,
        )
        .unwrap();

        let stored = store
            .put_asset(AssetUploadRequest {
                object_key: "guides/contact enrichment+v2/café résumé.webp".into(),
                bytes: payload.to_vec(),
                content_type: "image/webp".into(),
            })
            .await
            .unwrap();

        assert_eq!(
            stored.public_url,
            "https://assets.acmeapi.example/blog/guides/contact%20enrichment%2Bv2/caf%C3%A9%20r%C3%A9sum%C3%A9.webp"
        );
    }

    #[tokio::test]
    async fn s3_compatible_asset_store_uploads_signed_sigv4_put_to_wiremock_and_validates_public_url() {
        let server = MockServer::start().await;
        let payload = b"RIFF\x10\x00\x00\x00WEBPVP8Ltestbytes".to_vec();
        let expected_sha = format!("{:x}", Sha256::digest(&payload));

        Mock::given(method("PUT"))
            .and(path("/acmeapi-blog/blog/contact-enrichment-cover.webp"))
            .and(header("content-type", "image/webp"))
            .and(header("x-amz-content-sha256", expected_sha.as_str()))
            .respond_with(ResponseTemplate::new(200))
            .expect(1)
            .mount(&server)
            .await;

        let tmp = tempfile::tempdir().unwrap();
        let vault = Vault::new_file(tmp.path().join("secrets.vault"), b"test-master-key");
        vault
            .set_secret(
                "r2_acmeapi",
                r#"{"access_key_id":"R2ACCESS123","secret_access_key":"R2SECRET456"}"#,
            )
            .unwrap();

        let store = S3CompatibleAssetStore::from_vault(
            S3AssetStoreConfig {
                endpoint_url: server.uri(),
                bucket: "acmeapi-blog".into(),
                region: "auto".into(),
                public_base_url: "https://assets.acmeapi.example".into(),
                key_prefix: Some("blog".into()),
                secret_ref: Some("r2_acmeapi".into()),
            },
            &vault,
        )
        .unwrap();

        let stored = store
            .put_asset(AssetUploadRequest {
                object_key: "contact-enrichment-cover.webp".into(),
                bytes: payload.clone(),
                content_type: "image/webp".into(),
            })
            .await
            .unwrap();

        assert_eq!(
            stored.public_url,
            "https://assets.acmeapi.example/blog/contact-enrichment-cover.webp"
        );
        assert_eq!(stored.object_key, "blog/contact-enrichment-cover.webp");
        assert_eq!(stored.size_bytes, payload.len());

        let requests = server.received_requests().await.unwrap();
        assert_eq!(requests.len(), 1);
        let auth_hdr = requests[0]
            .headers
            .get("authorization")
            .unwrap()
            .to_str()
            .unwrap();
        assert!(auth_hdr.contains("AWS4-HMAC-SHA256 Credential=R2ACCESS123/"));
        assert!(auth_hdr.contains("/auto/s3/aws4_request"));
        assert!(auth_hdr.contains(
            "SignedHeaders=content-type;host;x-amz-content-sha256;x-amz-date, Signature="
        ));
        assert_eq!(requests[0].body, payload);
    }

    #[tokio::test]
    async fn local_asset_store_writes_files_and_blocks_path_traversal() {
        let tmp = tempfile::tempdir().unwrap();
        let store = LocalAssetStore::new(tmp.path().join("images"), "./images");

        let stored = store
            .put_asset(AssetUploadRequest {
                object_key: "covers/acmeapi-cover.webp".into(),
                bytes: b"webp-binary-data".to_vec(),
                content_type: "image/webp".into(),
            })
            .await
            .unwrap();

        assert_eq!(stored.public_url, "./images/covers/acmeapi-cover.webp");
        let path_on_disk = stored.local_path.expect("local path present");
        assert_eq!(std::fs::read(&path_on_disk).unwrap(), b"webp-binary-data");

        assert!(
            store
                .put_asset(AssetUploadRequest {
                    object_key: "../escape.webp".into(),
                    bytes: b"bad".to_vec(),
                    content_type: "image/webp".into(),
                })
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn local_asset_store_concurrent_put_asset_on_same_key_uses_unique_temp_files() {
        let tmp = tempfile::tempdir().unwrap();
        let store = LocalAssetStore::new(tmp.path().join("images"), "./images");

        let mut tasks = Vec::new();
        for idx in 0..16_usize {
            let store_clone = store.clone();
            let body = format!("webp-payload-version-{idx}").into_bytes();
            tasks.push(tokio::spawn(async move {
                store_clone
                    .put_asset(AssetUploadRequest {
                        object_key: "covers/contested-cover.webp".into(),
                        bytes: body,
                        content_type: "image/webp".into(),
                    })
                    .await
            }));
        }

        for t in tasks {
            let stored = t.await.unwrap().unwrap();
            assert_eq!(stored.public_url, "./images/covers/contested-cover.webp");
        }

        let covers_dir = tmp.path().join("images").join("covers");
        let final_bytes = std::fs::read(covers_dir.join("contested-cover.webp")).unwrap();
        assert!(String::from_utf8_lossy(&final_bytes).starts_with("webp-payload-version-"));

        let leftover_parts: Vec<_> = std::fs::read_dir(&covers_dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().ends_with(".part"))
            .collect();
        assert!(
            leftover_parts.is_empty(),
            "expected zero leftover .part temp files, got {leftover_parts:?}"
        );
    }
}

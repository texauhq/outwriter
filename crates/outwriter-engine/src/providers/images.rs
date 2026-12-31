use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;
use serde::{Deserialize, Serialize};

use resvg::usvg;

use crate::EngineError;
use crate::providers::cli::{CliRequest, CliRunner, StageRole};
use crate::secrets::Vault;
use crate::visuals::sanitize::{extract_svg_block, normalize_hex_color, sanitize_artwork_svg};
use crate::visuals::{
    BrandDesignTokens, BrandLogoAsset, CoverSpec, CoverStyle, InfographicSpec, RenderedVisual,
    bundled_fontdb, encode_dynamic_image, rasterize_logo_to_dynamic_image,
    render_cover_png_and_webp_with_tokens, render_infographic,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoverImageRequest {
    pub title: String,
    pub keyword: String,
    pub style: CoverStyle,
    pub brand_name: String,
    pub brand_color: String,
    pub style_prompt: Option<String>,
    pub artwork_svg_override: Option<String>,
    #[serde(default)]
    pub design_md: Option<String>,
    #[serde(default)]
    pub design_tokens: Option<BrandDesignTokens>,
    #[serde(default)]
    pub logo: Option<BrandLogoAsset>,
}

#[async_trait]
pub trait ImageProvider: Send + Sync {
    fn provider_id(&self) -> &'static str;

    async fn generate_cover(&self, req: &CoverImageRequest) -> Result<RenderedVisual, EngineError>;

    async fn generate_infographic(
        &self,
        spec: &InfographicSpec,
    ) -> Result<RenderedVisual, EngineError> {
        render_infographic(spec)
    }
}

#[derive(Clone)]
pub struct DeterministicSvgProvider {
    cli_runner: Option<Arc<dyn CliRunner>>,
    designer_timeout: Duration,
}

impl Default for DeterministicSvgProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl DeterministicSvgProvider {
    pub fn new() -> Self {
        Self {
            cli_runner: None,
            designer_timeout: Duration::from_secs(60),
        }
    }

    pub fn with_cli_runner(cli_runner: Arc<dyn CliRunner>) -> Self {
        Self {
            cli_runner: Some(cli_runner),
            designer_timeout: Duration::from_secs(60),
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.designer_timeout = timeout;
        self
    }

    fn build_svg_designer_prompt(req: &CoverImageRequest) -> String {
        let resolved_tokens = req
            .design_tokens
            .as_ref()
            .map(|t| t.clone().sanitized(&req.brand_color));
        let brand_hex = resolved_tokens
            .as_ref()
            .map(|t| t.primary_accent.clone())
            .unwrap_or_else(|| normalize_hex_color(&req.brand_color, "#4a3fd6"));
        let is_dark = resolved_tokens
            .as_ref()
            .map(BrandDesignTokens::is_dark)
            .unwrap_or_else(|| matches!(req.style, CoverStyle::Signature | CoverStyle::Blueprint));

        let palette_contract = if let Some(ref tok) = resolved_tokens {
            format!(
                "Theme mode: {}. Canvas behind this 400x400 slot is {} (card surface: {}, alt surface: {}). \
                 Use high-contrast layered geometric cards (`rx=\"16\"` or `rx=\"20\"`) and connectors in \
                 primary accent ({}), secondary accent ({}), verified/positive accent ({}), and text/stroke contrast ({}). {}",
                tok.theme_mode,
                tok.canvas_bg,
                tok.surface_bg,
                tok.surface_alt_bg,
                tok.primary_accent,
                tok.secondary_accent,
                tok.verified_accent,
                tok.text_primary,
                tok.illustration_rules
            )
        } else if is_dark {
            format!(
                "Canvas behind this 400x400 slot is DARK (#151133 / #0b1120). \
                 Use high-contrast layered geometric cards (`rx=\"16\"`) and connectors in primary accent ({brand_hex}), \
                 soft lavender/blue (#bbb5ff / #38bdf8), warm light fills (#fff8eb / #f8fafc), and mint/emerald verification green (#6ee7b7)."
            )
        } else {
            format!(
                "Canvas behind this 400x400 slot is LIGHT (#f8f9fe / #ffffff). \
                 Use clean architectural UI cards (`rx=\"16\"`), routing connectors, and status pills in \
                 primary accent ({brand_hex}), soft tint (#eef0ff), border (#c7d2fe), deep slate strokes (#0f172a), \
                 and emerald (#10b981) verification accents."
            )
        };

        let design_md_section = req
            .design_md
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|md| {
                let bounded: String = md.chars().take(3200).collect();
                format!("\nWebsite DESIGN.md specification:\n{bounded}\n")
            })
            .unwrap_or_default();

        let extra = req
            .style_prompt
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("topic-specific technical architecture or GTM data-flow diagram with layered cards, routing paths, and status indicators");

        format!(
            "Design a pure vector SVG architectural motif for a blog cover right-hand artwork panel.\n\
             Topic keyword: {}\n\
             Article title: {}\n\
             Brand name: {}\n\
             Primary accent color: {}\n\
             Cover layout theme: {}\n\
             Brand canvas & color schema: {}\n\
             Style guidance: {}{}\n\
             STRICT REQUIREMENTS:\n\
             1. Return ONLY a single `<svg viewBox=\"0 0 400 400\">...</svg>` element.\n\
             2. Compose a topic-specific visual metaphor (e.g., waterfall routing cascade, table columns & row gates, API request-to-verified-payload pipeline, or hub-and-spoke nodes). NEVER draw generic stock clip-art (no lightbulbs, handshakes, magnifying glasses, globes, or human stick figures).\n\
             3. Use only inline vector shapes (`path`, `rect`, `circle`, `line`, `polygon`, `defs`, `linearGradient`) that fill roughly x=24..376, y=24..376 with balanced breathing room.\n\
             4. Do NOT include `<text>`, `<script>`, `<foreignObject>`, `<image>`, or external URLs.",
            req.keyword,
            req.title,
            req.brand_name,
            brand_hex,
            req.style.as_str(),
            palette_contract,
            extra,
            design_md_section
        )
    }

    async fn try_design_artwork_via_cli(&self, req: &CoverImageRequest) -> Option<String> {
        let runner = self.cli_runner.as_ref()?;
        let resp = runner
            .run(CliRequest {
                role: StageRole::SvgDesigner,
                prompt: Self::build_svg_designer_prompt(req),
                allow_web_search: false,
                timeout: self.designer_timeout,
            })
            .await
            .ok()?;

        let svg_slice = extract_svg_block(&resp.text)?;
        let sanitized = sanitize_artwork_svg(svg_slice).ok()?;
        if sanitized.inner_xml.trim().is_empty() {
            return None;
        }

        // Verify standalone sanitized SVG parses into a non-empty `usvg::Tree` with drawable nodes
        let standalone_svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{} {} {} {}">{}</svg>"#,
            sanitized.view_box[0],
            sanitized.view_box[1],
            sanitized.view_box[2],
            sanitized.view_box[3],
            sanitized.inner_xml
        );
        let opts = usvg::Options {
            fontdb: bundled_fontdb(),
            ..usvg::Options::default()
        };
        let tree = usvg::Tree::from_str(&standalone_svg, &opts).ok()?;
        if !tree.root().has_children() {
            return None;
        }

        Some(svg_slice.to_string())
    }
}

#[async_trait]
impl ImageProvider for DeterministicSvgProvider {
    fn provider_id(&self) -> &'static str {
        "deterministic_svg"
    }

    async fn generate_cover(&self, req: &CoverImageRequest) -> Result<RenderedVisual, EngineError> {
        let tokens = req.design_tokens.as_ref();
        if let Some(custom) = req
            .artwork_svg_override
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            return render_cover_png_and_webp_with_tokens(
                &CoverSpec {
                    style: req.style,
                    title: req.title.clone(),
                    brand_color: req.brand_color.clone(),
                    brand_name: req.brand_name.clone(),
                    artwork_svg: Some(custom.to_string()),
                    logo: req.logo.clone(),
                },
                tokens,
            );
        }

        if let Some(cli_artwork) = self.try_design_artwork_via_cli(req).await
            && let Ok(rendered) = render_cover_png_and_webp_with_tokens(
                &CoverSpec {
                    style: req.style,
                    title: req.title.clone(),
                    brand_color: req.brand_color.clone(),
                    brand_name: req.brand_name.clone(),
                    artwork_svg: Some(cli_artwork),
                    logo: req.logo.clone(),
                },
                tokens,
            )
        {
            return Ok(rendered);
        }

        render_cover_png_and_webp_with_tokens(
            &CoverSpec {
                style: req.style,
                title: req.title.clone(),
                brand_color: req.brand_color.clone(),
                brand_name: req.brand_name.clone(),
                artwork_svg: None,
                logo: req.logo.clone(),
            },
            tokens,
        )
    }
}

#[derive(Clone)]
pub struct ExternalApiImageProvider {
    endpoint_url: String,
    vault: Arc<Vault>,
    secret_ref: String,
    model: Option<String>,
    client: reqwest::Client,
}

impl ExternalApiImageProvider {
    pub fn new(
        endpoint_url: impl Into<String>,
        vault: Arc<Vault>,
        secret_ref: impl Into<String>,
    ) -> Self {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(60))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            endpoint_url: endpoint_url.into(),
            vault,
            secret_ref: secret_ref.into(),
            model: None,
            client,
        }
    }

    pub fn with_model(mut self, model: impl Into<String>) -> Self {
        self.model = Some(model.into());
        self
    }

    pub fn with_client(mut self, client: reqwest::Client) -> Self {
        self.client = client;
        self
    }
}

#[async_trait]
impl ImageProvider for ExternalApiImageProvider {
    fn provider_id(&self) -> &'static str {
        "external_image_api"
    }

    async fn generate_cover(&self, req: &CoverImageRequest) -> Result<RenderedVisual, EngineError> {
        let api_key = self
            .vault
            .get_secret(&self.secret_ref)?
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| {
                EngineError::NotFound(format!(
                    "external image API key missing in Vault for {}",
                    self.secret_ref
                ))
            })?;

        let prompt = format!(
            "Editorial technical blog cover for '{}' ({}), brand color {}, style: {}",
            req.title,
            req.brand_name,
            normalize_hex_color(&req.brand_color, "#4a3fd6"),
            req.style_prompt
                .as_deref()
                .unwrap_or(req.style.as_str())
        );

        let mut payload = serde_json::json!({
            "prompt": prompt,
            "width": 2400,
            "height": 1260,
            "response_format": "b64_json"
        });
        if let Some(model) = self.model.as_deref() {
            payload["model"] = serde_json::Value::String(model.to_string());
        }

        let resp = self
            .client
            .post(self.endpoint_url.trim())
            .bearer_auth(api_key.trim())
            .json(&payload)
            .send()
            .await
            .map_err(|e| EngineError::External(format!("external image API request failed: {e}")))?;

        let status = resp.status();
        if !status.is_success() {
            let err_body = resp.text().await.unwrap_or_default();
            return Err(EngineError::External(format!(
                "external image API returned HTTP {status}: {err_body}"
            )));
        }

        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();

        let raw_body = resp.bytes().await.map_err(|e| {
            EngineError::External(format!("failed reading external image API response: {e}"))
        })?;

        if content_type.starts_with("image/") {
            return composite_logo_on_external_image(&raw_body, req.logo.as_ref());
        }

        let json_val: serde_json::Value = serde_json::from_slice(&raw_body).map_err(|e| {
            EngineError::External(format!("invalid JSON from external image API: {e}"))
        })?;

        let b64_str = json_val
            .get("data")
            .and_then(|d| d.get(0))
            .and_then(|item| item.get("b64_json"))
            .and_then(|v| v.as_str())
            .or_else(|| json_val.get("image_base64").and_then(|v| v.as_str()))
            .or_else(|| json_val.get("b64_json").and_then(|v| v.as_str()))
            .ok_or_else(|| {
                EngineError::External(
                    "external image API JSON response missing `data[0].b64_json` or `image_base64`"
                        .to_string(),
                )
            })?;

        let clean_b64 = b64_str
            .trim()
            .split_once(";base64,")
            .map(|(_, data)| data)
            .unwrap_or(b64_str.trim());

        let decoded_bytes = base64::engine::general_purpose::STANDARD
            .decode(clean_b64)
            .map_err(|e| {
                EngineError::External(format!("invalid base64 image from external API: {e}"))
            })?;

        composite_logo_on_external_image(&decoded_bytes, req.logo.as_ref())
    }
}

fn composite_logo_on_external_image(
    raw_bytes: &[u8],
    logo: Option<&BrandLogoAsset>,
) -> Result<RenderedVisual, EngineError> {
    let mut canvas = image::load_from_memory(raw_bytes).map_err(|e| {
        EngineError::External(format!("failed to decode external image payload: {e}"))
    })?;

    if let Some(asset) = logo
        && let Ok(resized) = rasterize_logo_to_dynamic_image(
            asset,
            if asset.has_wordmark { 360 } else { 88 },
            88,
        )
    {
        let pad = 16_u32;
        let pill_w = resized.width() + pad * 2;
        let pill_h = resized.height() + pad * 2;
        let mut pill = image::RgbaImage::new(pill_w, pill_h);
        for px in pill.pixels_mut() {
            *px = image::Rgba([255, 255, 255, 236]);
        }
        image::imageops::overlay(&mut canvas, &pill, 64, 64);
        image::imageops::overlay(&mut canvas, &resized, 64 + i64::from(pad), 64 + i64::from(pad));
    }

    encode_dynamic_image(canvas, String::new())
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use tokio::sync::mpsc;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::providers::cli::{CliKind, CliRequest, CliResponse, CliStreamEvent, StageRole};
    use crate::visuals::{CoverSpec, render_cover_png_and_webp};

    struct FakeSvgCli {
        captured_roles: Mutex<Vec<StageRole>>,
        reply: Result<String, String>,
    }

    #[async_trait]
    impl CliRunner for FakeSvgCli {
        async fn run(&self, req: CliRequest) -> Result<CliResponse, EngineError> {
            self.captured_roles.lock().unwrap().push(req.role);
            match &self.reply {
                Ok(text) => Ok(CliResponse {
                    provider: CliKind::Claude,
                    text: text.clone(),
                    duration_ms: 12,
                }),
                Err(msg) => Err(EngineError::External(msg.clone())),
            }
        }

        async fn stream(
            &self,
            req: CliRequest,
            _tx: mpsc::Sender<CliStreamEvent>,
        ) -> Result<CliResponse, EngineError> {
            self.run(req).await
        }
    }

    #[tokio::test]
    async fn deterministic_svg_provider_uses_svg_designer_cli_and_falls_back_when_cli_missing_or_malformed() {
        let req = CoverImageRequest {
            title: "Waterfall Contact Enrichment Architecture".into(),
            keyword: "contact enrichment api".into(),
            style: CoverStyle::Blueprint,
            brand_name: "AcmeAPI".into(),
            brand_color: "#4a3fd6".into(),
            style_prompt: None,
            artwork_svg_override: None,
            design_md: None,
            design_tokens: None,
            logo: None,
        };

        // 1. Pure procedural mode (no CLI configured)
        let pure_provider = DeterministicSvgProvider::new();
        let pure_out = pure_provider.generate_cover(&req).await.unwrap();
        assert_eq!((pure_out.width, pure_out.height), (2400, 1260));
        assert!(pure_out.webp_bytes.len() > 2_000);

        // 2. CLI returns markdown-fenced SVG containing untrusted <script> + custom vector motif
        let cli_ok = Arc::new(FakeSvgCli {
            captured_roles: Mutex::new(Vec::new()),
            reply: Ok(
                "```svg\n<svg viewBox=\"0 0 400 400\"><script>evil()</script><polygon id=\"bespokeHex\" points=\"200,40 340,120 340,280 200,360 60,280 60,120\" fill=\"#4a3fd6\" fill-opacity=\"0.25\" stroke=\"#4a3fd6\" stroke-width=\"4\"/></svg>\n```"
                    .into(),
            ),
        });
        let cli_provider = DeterministicSvgProvider::with_cli_runner(cli_ok.clone());
        let cli_out = cli_provider.generate_cover(&req).await.unwrap();
        assert_eq!(
            *cli_ok.captured_roles.lock().unwrap(),
            vec![StageRole::SvgDesigner]
        );
        assert_eq!((cli_out.width, cli_out.height), (2400, 1260));
        assert!(cli_out.svg.contains("bespokeHex"));
        assert!(!cli_out.svg.contains("<script"));

        // 3. CLI returns broken non-XML text -> provider falls back cleanly to procedural brand art
        let cli_broken = Arc::new(FakeSvgCli {
            captured_roles: Mutex::new(Vec::new()),
            reply: Ok("Sorry, I could not generate an SVG diagram right now.".into()),
        });
        let fallback_provider = DeterministicSvgProvider::with_cli_runner(cli_broken);
        let fb_out = fallback_provider.generate_cover(&req).await.unwrap();
        assert_eq!((fb_out.width, fb_out.height), (2400, 1260));
        assert!(fb_out.webp_bytes.len() > 2_000);
    }

    #[tokio::test]
    async fn deterministic_svg_provider_falls_back_to_procedural_art_when_cli_svg_is_rejected_by_usvg() {
        let req = CoverImageRequest {
            title: "Fallback When usvg Rejects CLI Artwork".into(),
            keyword: "contact enrichment api".into(),
            style: CoverStyle::Signature,
            brand_name: "AcmeAPI".into(),
            brand_color: "#4a3fd6".into(),
            style_prompt: None,
            artwork_svg_override: None,
            design_md: None,
            design_tokens: None,
            logo: None,
        };

        // Valid XML with allowlisted tags that passes `sanitize_artwork_svg` (`inner_xml` non-empty),
        // but `usvg` rejects all invalid path/dangling-use nodes leaving an empty render tree.
        let cli_empty_usvg = Arc::new(FakeSvgCli {
            captured_roles: Mutex::new(Vec::new()),
            reply: Ok(
                r##"<svg viewBox="0 0 400 400"><path id="unrenderablePath" d="INVALID_SVG_PATH_DATA"/><use href="#danglingTarget"/></svg>"##
                    .into(),
            ),
        });
        let provider = DeterministicSvgProvider::with_cli_runner(cli_empty_usvg);
        let out = provider
            .generate_cover(&req)
            .await
            .expect("must fall back cleanly to procedural cover artwork");
        assert_eq!((out.width, out.height), (2400, 1260));
        assert!(
            out.svg.contains("procGrad") && !out.svg.contains("unrenderablePath"),
            "expected fallback to procedural artwork when usvg produces zero drawable nodes"
        );
    }

    #[tokio::test]
    async fn external_api_image_provider_stays_dormant_until_called_and_fetches_authenticated_image_via_wiremock() {
        let server = MockServer::start().await;

        let sample_visual = render_cover_png_and_webp(&CoverSpec {
            style: CoverStyle::Signature,
            title: "Sample".into(),
            brand_color: "#4a3fd6".into(),
            brand_name: "AcmeAPI".into(),
            artwork_svg: None,
            logo: None,
        })
        .unwrap();
        let b64_png = base64::engine::general_purpose::STANDARD.encode(&sample_visual.png_bytes);

        Mock::given(method("POST"))
            .and(path("/v1/images/generations"))
            .and(header("authorization", "Bearer ext_img_secret_999"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "data": [{ "b64_json": b64_png }]
            })))
            .mount(&server)
            .await;

        let tmp = tempfile::tempdir().unwrap();
        let vault = Arc::new(Vault::new_file(
            tmp.path().join("secrets.vault"),
            b"test-master-key",
        ));

        let provider = ExternalApiImageProvider::new(
            format!("{}/v1/images/generations", server.uri()),
            vault.clone(),
            "external_image_api_key",
        );

        // Zero calls while dormant / uninvoked
        assert_eq!(server.received_requests().await.unwrap().len(), 0);

        let req = CoverImageRequest {
            title: "Contact Enrichment API".into(),
            keyword: "contact enrichment api".into(),
            style: CoverStyle::Signature,
            brand_name: "AcmeAPI".into(),
            brand_color: "#4a3fd6".into(),
            style_prompt: Some("clean isometric technical vector".into()),
            artwork_svg_override: None,
            design_md: None,
            design_tokens: None,
            logo: None,
        };

        // Missing Vault secret fails before network dispatch
        assert!(provider.generate_cover(&req).await.is_err());
        assert_eq!(server.received_requests().await.unwrap().len(), 0);

        // Store secret -> explicit opt-in call succeeds and returns PNG + WebP
        vault
            .set_secret("external_image_api_key", "ext_img_secret_999")
            .unwrap();
        let out = provider.generate_cover(&req).await.unwrap();
        assert_eq!((out.width, out.height), (2400, 1260));
        assert!(out.png_bytes.len() > 2_000);
        assert!(out.webp_bytes.len() > 2_000);
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }
}

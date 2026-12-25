//! `verify_browser` — Mini-CUA headless browser automation and visual QA.

use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};

use crate::error::{CoreError, ToolError};
use crate::intent::Intent;
use crate::picture;
use crate::runtime_verify::cdp::visual;
use crate::runtime_verify::{VerifyArtifact, VerifyArtifactKind, VerifyOrchestrator};
use crate::tool::{Narration, Tool, ToolCtx, ToolOutput};

pub struct VerifyBrowser {
    orch: Arc<VerifyOrchestrator>,
}

impl VerifyBrowser {
    pub fn new(orch: Arc<VerifyOrchestrator>) -> Self {
        VerifyBrowser { orch }
    }
}

#[async_trait]
impl Tool for VerifyBrowser {
    fn name(&self) -> &str {
        "verify_browser"
    }

    fn description(&self) -> &str {
        "Drive and inspect the running web app via native CDP (open, snapshot, click, type, press, scroll, viewport, screenshot, audit)."
    }

    fn properties(&self) -> Value {
        json!({
            "action": {
                "type": "string",
                "enum": ["open", "snapshot", "click", "type", "press", "scroll", "viewport", "screenshot", "audit"]
            },
            "url": { "type": "string" },
            "ref": { "type": "string", "description": "Element ref from snapshot, e.g. 'e14'." },
            "x": { "type": "number" },
            "y": { "type": "number" },
            "text": { "type": "string" },
            "submit": { "type": "boolean" },
            "key": { "type": "string" },
            "direction": { "type": "string", "enum": ["up", "down", "left", "right"] },
            "width": { "type": "integer" },
            "height": { "type": "integer" },
            "theme": { "type": "string", "enum": ["light", "dark"] },
            "screenshot_mode": {
                "type": "string",
                "enum": ["viewport", "full", "som", "contact_sheet", "diff"]
            }
        })
    }

    fn required(&self) -> &[&str] {
        &["action"]
    }

    fn narration(&self) -> Narration {
        Narration::Interface
    }

    fn intents(&self) -> &'static [Intent] {
        &[Intent::Agent, Intent::Plan]
    }

    fn target(&self, input: &Value) -> Option<String> {
        let action = input.get("action").and_then(|v| v.as_str())?;
        let extra = input
            .get("url")
            .or_else(|| input.get("ref"))
            .or_else(|| input.get("screenshot_mode"))
            .and_then(|v| v.as_str());
        Some(match extra {
            Some(e) => format!("{action} {e}"),
            None => action.to_string(),
        })
    }

    async fn run(&self, ctx: &ToolCtx, input: Value) -> Result<ToolOutput, ToolError> {
        ctx.check_cancelled()?;
        let action = input
            .get("action")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::failed("missing `action`"))?;

        match action {
            "open" => {
                let url = input
                    .get("url")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| ToolError::failed("`open` requires `url`"))?
                    .to_string();
                let (telemetry, _) = self
                    .orch
                    .with_browser(&ctx.cancel, async move |b, _, _, _| b.open(&url).await)
                    .await
                    .map_err(|e| ToolError::failed(e.to_string()))?;
                Ok(ToolOutput::new(telemetry))
            }
            "snapshot" => {
                let (snap, _) = self
                    .orch
                    .with_browser(&ctx.cancel, async move |b, _, _, _| b.snapshot().await)
                    .await
                    .map_err(|e| ToolError::failed(e.to_string()))?;
                Ok(ToolOutput::new(snap))
            }
            "click" => {
                let r = input.get("ref").and_then(|v| v.as_str()).map(str::to_string);
                let x = input.get("x").and_then(|v| v.as_f64());
                let y = input.get("y").and_then(|v| v.as_f64());
                let (telemetry, _) = self
                    .orch
                    .with_browser(&ctx.cancel, async move |b, _, _, _| {
                        b.click(r.as_deref(), x, y).await
                    })
                    .await
                    .map_err(|e| ToolError::failed(e.to_string()))?;
                Ok(ToolOutput::new(telemetry))
            }
            "type" => {
                let r = input.get("ref").and_then(|v| v.as_str()).map(str::to_string);
                let x = input.get("x").and_then(|v| v.as_f64());
                let y = input.get("y").and_then(|v| v.as_f64());
                let text = input
                    .get("text")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| ToolError::failed("`type` requires `text`"))?
                    .to_string();
                let submit = input
                    .get("submit")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let (telemetry, _) = self
                    .orch
                    .with_browser(&ctx.cancel, async move |b, _, _, _| {
                        b.type_text(r.as_deref(), x, y, &text, submit).await
                    })
                    .await
                    .map_err(|e| ToolError::failed(e.to_string()))?;
                Ok(ToolOutput::new(telemetry))
            }
            "press" => {
                let key = input
                    .get("key")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| ToolError::failed("`press` requires `key`"))?
                    .to_string();
                let (telemetry, _) = self
                    .orch
                    .with_browser(&ctx.cancel, async move |b, _, _, _| b.press_key(&key).await)
                    .await
                    .map_err(|e| ToolError::failed(e.to_string()))?;
                Ok(ToolOutput::new(telemetry))
            }
            "scroll" => {
                let dir = input
                    .get("direction")
                    .and_then(|v| v.as_str())
                    .unwrap_or("down")
                    .to_string();
                let (msg, _) = self
                    .orch
                    .with_browser(&ctx.cancel, async move |b, _, _, _| b.scroll(&dir).await)
                    .await
                    .map_err(|e| ToolError::failed(e.to_string()))?;
                Ok(ToolOutput::new(msg))
            }
            "viewport" => {
                let width = input
                    .get("width")
                    .and_then(|v| v.as_u64())
                    .map(|v| v as u32);
                let height = input
                    .get("height")
                    .and_then(|v| v.as_u64())
                    .map(|v| v as u32);
                let theme = input
                    .get("theme")
                    .and_then(|v| v.as_str())
                    .map(str::to_string);
                self.orch
                    .with_browser(&ctx.cancel, async move |b, _, _, _| {
                        b.set_viewport(width, height, theme.as_deref()).await
                    })
                    .await
                    .map_err(|e| ToolError::failed(e.to_string()))?;
                Ok(ToolOutput::new("Viewport updated.".into()))
            }
            "screenshot" => {
                let mode = input
                    .get("screenshot_mode")
                    .and_then(|v| v.as_str())
                    .unwrap_or("viewport")
                    .to_string();
                let ((png, artifact), _) = self
                    .orch
                    .with_browser(&ctx.cancel, async move |b, dir, cfg, sess| {
                        capture_mode(b, dir, cfg, sess, &mode).await
                    })
                    .await
                    .map_err(|e| ToolError::failed(e.to_string()))?;
                self.orch.record_artifact(artifact.clone()).await;
                let mut out = ToolOutput::new(format!(
                    "Captured {} screenshot: {}",
                    artifact.label, artifact.path
                ));
                if ctx.vision {
                    if let Ok(pic) = picture::prepare(png) {
                        out = out.picture(artifact.label, pic);
                    }
                }
                Ok(out)
            }
            "audit" => {
                let summary = self
                    .orch
                    .run_browser_audit(&ctx.cancel)
                    .await
                    .map_err(|e| ToolError::failed(e.to_string()))?;
                Ok(ToolOutput::new(summary))
            }
            other => Err(ToolError::failed(format!("unknown action `{other}`"))),
        }
    }
}

async fn capture_mode(
    b: &mut crate::runtime_verify::cdp::RustCdpDriver,
    artifacts_dir: &Path,
    cfg: &crate::runtime_verify::config::VerifyProjectConfig,
    session_id: &str,
    mode: &str,
) -> Result<(Vec<u8>, VerifyArtifact), CoreError> {
    let route = b.current_url().to_string();
    let id = format!("art-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);

    let (png, kind, label, diff_percent) = match mode {
        "full" => (
            b.capture_png(true).await?,
            VerifyArtifactKind::Screenshot,
            "Full page".to_string(),
            None,
        ),
        "som" => (
            b.capture_som_png().await?,
            VerifyArtifactKind::Som,
            "Set-of-Mark".to_string(),
            None,
        ),
        "contact_sheet" => {
            let orig_vp = b.viewport();
            let orig_theme = b.theme().to_string();
            let viewports = VerifyOrchestrator::parse_viewports(&cfg.ui.viewports);
            let viewports = if viewports.is_empty() {
                vec![(1440, 900)]
            } else {
                viewports
            };
            let themes = if cfg.ui.themes.is_empty() {
                vec!["light".to_string()]
            } else {
                cfg.ui.themes.clone()
            };
            let mut tiles = Vec::new();
            for (w, h) in viewports.into_iter().take(2) {
                for theme in themes.iter().take(2) {
                    let _ = b.set_viewport(Some(w), Some(h), Some(theme)).await;
                    if let Ok(tile_png) = b.capture_png(false).await {
                        tiles.push((format!("{w}x{h} {theme}"), tile_png));
                    }
                }
            }
            let _ = b
                .set_viewport(Some(orig_vp.0), Some(orig_vp.1), Some(&orig_theme))
                .await;
            let sheet = visual::render_contact_sheet(&tiles).map_err(CoreError::Config)?;
            (
                sheet,
                VerifyArtifactKind::ContactSheet,
                "Contact sheet".to_string(),
                None,
            )
        }
        "diff" => {
            let current = b.capture_png(false).await?;
            let key = format!("{route}@{}x{}@{}", b.viewport().0, b.viewport().1, b.theme());
            if let Some(baseline) = b.get_baseline(&key) {
                let (diff_png, pct) =
                    visual::render_before_after_diff(baseline, &current, &b.theme().to_uppercase())
                        .map_err(CoreError::Config)?;
                (
                    diff_png,
                    VerifyArtifactKind::BeforeAfterDiff,
                    "Before / After diff".to_string(),
                    Some(pct),
                )
            } else {
                b.set_baseline(key, current.clone());
                (
                    current,
                    VerifyArtifactKind::Screenshot,
                    "Baseline captured".to_string(),
                    None,
                )
            }
        }
        _ => (
            b.capture_png(false).await?,
            VerifyArtifactKind::Screenshot,
            "Viewport".to_string(),
            None,
        ),
    };

    let filename = format!("{id}.png");
    let abs = artifacts_dir.join(&filename);
    std::fs::write(&abs, &png)
        .map_err(|e| CoreError::Config(format!("failed to save screenshot artifact: {e}")))?;
    let rel_path = format!(".yaca/verify-artifacts/{session_id}/{filename}");

    Ok((
        png,
        VerifyArtifact {
            id,
            kind,
            label,
            path: rel_path,
            route: (!route.is_empty()).then_some(route),
            diff_percent,
        },
    ))
}

//! Reading a file: code, text, images, PDFs, Office documents, and notebooks.
//!
//! Captioned by the interface: the path is known exactly and is what the human
//! clicks to inspect the file or image in the side panel.

use async_trait::async_trait;
use serde_json::{json, Value};

use std::path::{Path, PathBuf};

use super::{files, notebook, pdf};
use super::{Narration, Tool, ToolCtx, ToolOutput};
use crate::error::ToolError;
use crate::intent::Intent;
use crate::office::{self, Kind};
use crate::permission::PermissionNeed;
use crate::picture::{self, PictureError};
use crate::workspace::Workspace;

/// Cap for a single call. More only with explicit `offset`/`limit`:
/// otherwise a single `read_file` consumes the context window.
const DEFAULT_LIMIT: usize = 2_000;
/// Long lines are truncated: a single-line minified bundle can
/// blow out the entire window.
const MAX_LINE_CHARS: usize = 2_000;
/// How much of the file one call hands the model, in bytes, line numbers
/// included. The two limits above do not bound it: two thousand lines of a
/// wide CSV are two megabytes, more than a whole context window from one call,
/// and it stays in the window for every request after. Sized so that the
/// default window of ordinary code — about forty characters a line — still
/// arrives whole: roughly 25k tokens.
const MAX_OUTPUT_BYTES: usize = 100_000;

pub struct ReadFile;

#[async_trait]
impl Tool for ReadFile {
    fn name(&self) -> &'static str {
        "Read"
    }

    fn description(&self) -> &'static str {
        "Read a file: code, text, images, PDFs, Office documents, or Jupyter notebooks. \
         For text files, returns numbered lines; use offset and limit for large files. \
         For image files (PNG, JPEG, GIF, WebP, BMP — screenshots, design mocks, diagrams, \
         charts, photos), the image is shown to you right after the results of this batch \
         of calls; a large image is scaled down to 1568 pixels on its long edge first. \
         Use Read for images the human did not attach (you already see attached ones) and \
         to inspect screenshots you create. SVG is read as text. \
         A PDF comes back as its text, page by page: one of up to 10 pages is read \
         whole, a longer one needs `pages` (at most 20 per call). A scanned page has \
         no text to return. \
         A .docx, .xlsx or .pptx comes back as its text: paragraphs, headings and tables \
         for Word, a sheet at a time for Excel, a slide at a time with the speaker notes \
         for PowerPoint. The pictures inside are shown to you after the text; \
         ExtractImages writes them out as files. \
         A Jupyter notebook (.ipynb) comes back as its cells, each \
         with its number, id and outputs; offset and limit then count cells."
    }

    fn properties(&self) -> Value {
        json!({
            "path": {
                "type": "string",
                "description": "Path to the file, relative to the project root or absolute.",
            },
            "offset": {
                "type": "integer",
                "minimum": 1,
                "description": "Line number to start from, 1-indexed.",
            },
            "limit": {
                "type": "integer",
                "minimum": 1,
                "description": "Number of lines to read.",
            },
            "pages": {
                "type": "string",
                "description": "PDF only: the pages to read, e.g. \"3\" or \"3-7\".",
            },
        })
    }

    fn required(&self) -> &'static [&'static str] {
        &["path"]
    }

    fn narration(&self) -> Narration {
        Narration::Interface
    }

    /// Reading modifies nothing and asks for nothing.
    fn concurrent(&self) -> bool {
        true
    }

    fn intents(&self) -> &'static [Intent] {
        &[Intent::Plan, Intent::Agent]
    }


    fn target(&self, input: &Value) -> Option<String> {
        input["path"].as_str().map(str::to_owned)
    }

    fn permission(&self, ws: &Workspace, input: &Value) -> Option<PermissionNeed> {
        let raw = input["path"].as_str()?;
        let abs = ws.resolve_new(raw).ok()?;
        files::read_need(ws, self.name(), raw, abs)
    }

    async fn run(&self, ctx: &ToolCtx, input: Value) -> Result<ToolOutput, ToolError> {
        let raw_path = input["path"]
            .as_str()
            .ok_or_else(|| ToolError::failed("path is required"))?;

        let resolved = ctx.ws.resolve_new(raw_path)?;
        if picture::is_picture(&resolved) {
            return read_image(ctx, raw_path).await;
        }

        if let Some(kind) = crate::office::Kind::of(&resolved) {
            return read_office(ctx, resolved, kind).await;
        }
        if is_pdf(&resolved) {
            return read_pdf(ctx, resolved, &input).await;
        }

        // Reading moves to a blocking executor: a large file on a network
        // drive would otherwise stall the entire session — along with the event
        // channel and cancellation, — and in a §5.4 batch would block adjacent
        // reads that should run together.
        let ws = ctx.ws.clone();
        let raw = raw_path.to_string();
        let target = tokio::task::spawn_blocking(move || files::look_in(&ws, &raw))
            .await
            .map_err(|_| ToolError::failed("reading file did not complete"))??;

        if target.abs.is_dir() {
            return Err(ToolError::failed(format!(
                "{raw_path} is a directory, not a file"
            )));
        }
        let Some(text) = target.current else {
            return Err(ToolError::failed(format!("not found: {raw_path}")));
        };

        let offset = input["offset"].as_u64().unwrap_or(1).max(1) as usize;
        let limit = input["limit"].as_u64().unwrap_or(DEFAULT_LIMIT as u64) as usize;

        if notebook::is_notebook(&target.abs) {
            let shown = notebook::render(&text, &target.rel, offset, limit, MAX_OUTPUT_BYTES)?;
            remember(ctx, &target.abs);
            let mut out = shown.text;
            let truncated = shown.end < shown.total;
            if truncated || offset > 1 {
                out.push_str(&format!(
                    "[showing cells {offset}–{} of {}]\n",
                    shown.end, shown.total
                ));
            }
            return Ok(ToolOutput::new(out)
                .items(shown.total as u32)
                .truncated(truncated));
        }

        let all: Vec<&str> = text.lines().collect();
        let total = all.len();
        let start = offset - 1;

        if start >= total && total > 0 {
            return Err(ToolError::failed(format!(
                "file has {total} lines, requested line {offset}"
            )));
        }

        let window = start.saturating_add(limit).min(total);
        let mut out = String::new();
        // The last line shown, which the budget may put before the window's
        // end. The first line always fits: a clipped line is a few kilobytes.
        let mut end = start;
        for (i, line) in all[start..window].iter().enumerate() {
            ctx.check_cancelled()?;
            let n = start + i + 1;
            let shown: String = if line.chars().count() > MAX_LINE_CHARS {
                line.chars().take(MAX_LINE_CHARS).collect::<String>() + " …[line truncated]"
            } else {
                (*line).to_string()
            };
            let row = format!("{n:>6}\t{shown}\n");
            if out.len() + row.len() > MAX_OUTPUT_BYTES {
                break;
            }
            out.push_str(&row);
            end = n;
        }

        remember(ctx, &target.abs);

        let truncated = end < total;
        if truncated {
            out.push_str(&format!(
                "\n[showing lines {}–{} of {total}]\n",
                start + 1,
                end
            ));
        }
        if total == 0 {
            out.push_str("[file is empty]\n");
        }

        Ok(ToolOutput::new(out)
            .items(total as u32)
            .truncated(truncated))
    }
}

/// File read — registry remembered the fingerprint (§8, read-before-edit).
/// For a file that only exists in the change set, there is no fingerprint:
/// there will be nothing to compare it against, and that is correct.
fn remember(ctx: &ToolCtx, abs: &Path) {
    if ctx.ws.fingerprint(abs).is_some() {
        ctx.ws.mark_read(abs);
    } else {
        ctx.ws.mark_authored(abs);
    }
}

/// Looks at an image file and attaches its pixels for the model.
///
/// Not marked as text-read for `Edit` (binary images are not edited as text),
/// but external images approved via permission are remembered for UI preview.
async fn read_image(ctx: &ToolCtx, raw: &str) -> Result<ToolOutput, ToolError> {
    // Before decoding: there is nothing this could give a model that cannot
    // see, and a result saying "here is the image" with no image after it would
    // have it describe what it never saw.
    if !ctx.vision {
        return Err(ToolError::failed_with(
            "model does not support images",
            "The model in use does not accept images, so the file cannot be \
             shown to you. Say so, rather than guessing at what is in it.",
        ));
    }

    let abs = ctx.ws.resolve_existing(raw)?;
    if abs.is_dir() {
        return Err(ToolError::failed(format!(
            "{raw} is a directory, not a file"
        )));
    }
    ctx.ws.allow_external_image(&abs);
    let name = ctx.ws.display(&abs);

    // Decoding a large image takes a while, and the rest of the batch should
    // not wait behind it.
    let loaded = tokio::task::spawn_blocking(move || picture::load(&abs))
        .await
        .map_err(|_| ToolError::failed("failed to read image"))?;
    let picture = loaded.map_err(|err| match err {
        PictureError::NotAPicture => ToolError::failed(format!("{name}: {err}")),
        other => ToolError::failed(format!("{name}: {other}")),
    })?;
    ctx.check_cancelled()?;

    let mut text = format!("{name}: {}×{}", picture.width, picture.height);
    if let Some((width, height)) = picture.scaled_from {
        text.push_str(&format!(", scaled down from {width}×{height}"));
    }
    let mut out = ToolOutput::new(text).picture(name.clone(), picture);
    out.meta.pictures.push(name);
    Ok(out)
}

fn is_pdf(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

/// A PDF's text, by page. Not marked as read: there is no text in the file
/// itself an edit could anchor on.
async fn read_pdf(ctx: &ToolCtx, abs: PathBuf, input: &Value) -> Result<ToolOutput, ToolError> {
    let shown = ctx.ws.display(&abs);
    let pages = input["pages"].as_str().map(pdf::parse_pages).transpose()?;
    if abs.is_dir() {
        return Err(ToolError::failed(format!(
            "{shown} is a directory, not a file"
        )));
    }
    let name = shown.clone();
    let read = tokio::task::spawn_blocking(move || {
        let bytes = std::fs::read(&abs).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => ToolError::failed(format!("not found: {name}")),
            _ => ToolError::failed(e.to_string()),
        })?;
        pdf::read(&bytes, &name, pages)
    })
    .await
    .map_err(|_| ToolError::failed("reading the PDF did not complete"))??;

    let mut text = read.text;
    let partial = read.shown < read.total;
    if partial {
        text.push_str(&format!("[{} of {} pages shown]\n", read.shown, read.total));
    }
    if !read.empty.is_empty() && read.empty.len() as u32 == read.shown {
        text.push_str(
            "[no page here has a text layer: this looks like a scanned document, \
             and its text cannot be read]\n",
        );
    }
    if text.len() > MAX_OUTPUT_BYTES {
        let mut end = MAX_OUTPUT_BYTES;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push_str("\n[text cut: ask for fewer pages]\n");
    }
    Ok(ToolOutput::new(text).items(read.total).truncated(partial))
}

/// The text of a Word, Excel or PowerPoint file, with the pictures it embeds.
///
/// Not marked as read: there is no text in the file itself that an edit could
/// anchor on, and a document is changed by a script, not by `Edit`.
async fn read_office(ctx: &ToolCtx, abs: PathBuf, kind: Kind) -> Result<ToolOutput, ToolError> {
    let shown = ctx.ws.display(&abs);
    if abs.is_dir() {
        return Err(ToolError::failed(format!(
            "{shown} is a directory, not a file"
        )));
    }
    let name = shown.clone();
    let extracted = tokio::task::spawn_blocking(move || {
        let bytes = std::fs::read(&abs).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => ToolError::failed(format!("not found: {name}")),
            _ => ToolError::failed(e.to_string()),
        })?;
        office::read(kind, &bytes, &name)
    })
    .await
    .map_err(|_| ToolError::failed("reading the document did not complete"))??;
    ctx.check_cancelled()?;

    let mut text = format!("{shown}: {}\n", kind.label());
    if extracted.text.trim().is_empty() {
        text.push_str("[the file has no text of its own]\n");
    } else {
        text.push('\n');
        text.push_str(&extracted.text);
        text.push('\n');
    }

    // A deck of screenshots, or a scan pasted into Word, is nothing but
    // pictures; showing them is the difference between "empty file" and the
    // document itself.
    let (shown_pictures, media) = if extracted.media.is_empty() {
        (Vec::new(), 0)
    } else {
        let total = extracted.media.len();
        let vision = ctx.vision;
        let label = shown.clone();
        let media = extracted.media;
        let pictures = tokio::task::spawn_blocking(move || {
            if !vision {
                return Vec::new();
            }
            media
                .iter()
                .take(office::MAX_PICTURES)
                .filter_map(|media| {
                    picture::prepare(media.bytes.clone())
                        .ok()
                        .map(|picture| (format!("{label} · {}", media.name), picture))
                })
                .collect::<Vec<_>>()
        })
        .await
        .map_err(|_| ToolError::failed("reading the pictures did not complete"))?;
        (pictures, total)
    };

    if media > 0 {
        text.push_str(&format!(
            "[{media} picture(s) embedded in the file; {} shown to you. Other formats are not \
             ones you can see. ExtractImages writes all of them out as files.]\n",
            shown_pictures.len()
        ));
    }

    let truncated = extracted.truncated;
    Ok(ToolOutput::new(text)
        .truncated(truncated)
        .pictures(shown_pictures))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;
    use crate::tool::tests_support::ctx_for;

    #[tokio::test]
    async fn numbers_lines_and_marks_read() {
        let dir = TempDir::new();
        dir.write("a.rs", "first\nsecond\nthird\n");
        let (ctx, ws) = ctx_for(&dir);

        let out = ReadFile.run(&ctx, json!({ "path": "a.rs" })).await.unwrap();

        assert!(out.text.contains("     1\tfirst"));
        assert!(out.text.contains("     3\tthird"));
        assert_eq!(out.meta.items, Some(3));
        assert!(!out.meta.truncated);
        assert!(ws.was_read(&ws.resolve_existing("a.rs").unwrap()));
    }

    #[tokio::test]
    async fn window_by_offset_and_limit() {
        let dir = TempDir::new();
        dir.write("a.rs", "1\n2\n3\n4\n5\n");
        let (ctx, _ws) = ctx_for(&dir);

        let out = ReadFile
            .run(&ctx, json!({ "path": "a.rs", "offset": 2, "limit": 2 }))
            .await
            .unwrap();

        assert!(out.text.contains("     2\t2"));
        assert!(out.text.contains("     3\t3"));
        assert!(!out.text.contains("\t4"));
        assert!(out.meta.truncated);
    }

    #[tokio::test]
    async fn a_wide_file_is_cut_to_a_budget_and_says_where() {
        let dir = TempDir::new();
        let line = "x".repeat(1_000);
        dir.write("wide.csv", &format!("{line}\n").repeat(2_000));
        let (ctx, _ws) = ctx_for(&dir);

        let out = ReadFile
            .run(&ctx, json!({ "path": "wide.csv" }))
            .await
            .unwrap();

        // Two thousand lines of a thousand characters is two megabytes — more
        // than a whole context window, from one call.
        assert!(
            out.text.len() <= MAX_OUTPUT_BYTES + 100,
            "{} bytes",
            out.text.len()
        );
        assert!(out.meta.truncated);
        assert!(!out.text.contains("  2000\t"));
        // The footer is how the model finds out where to go on from.
        assert!(
            out.text.contains("of 2000]"),
            "{:?}",
            out.text.lines().last()
        );
    }

    #[tokio::test]
    async fn an_ordinary_file_of_the_default_window_still_fits_whole() {
        let dir = TempDir::new();
        let line = format!("    let value = compute(input, &config);{}", " ");
        dir.write("a.rs", &format!("{line}\n").repeat(2_000));
        let (ctx, _ws) = ctx_for(&dir);

        let out = ReadFile.run(&ctx, json!({ "path": "a.rs" })).await.unwrap();

        assert!(!out.meta.truncated);
        assert!(out.text.contains("  2000\t"));
    }

    #[tokio::test]
    async fn external_file_asks_permission() {
        let dir = TempDir::new();
        dir.write("a.rs", "x");
        let outside = TempDir::new();
        let ext = outside.write("ext.rs", "outside\n");

        let (code_ctx, code_ws) = ctx_for(&dir);
        let ext_str = ext.to_string_lossy().to_string();
        assert!(
            ReadFile
                .permission(&code_ws, &json!({ "path": ext_str }))
                .is_some(),
            "reading outside the project must require permission in non-bypass mode"
        );
        let out = ReadFile
            .run(&code_ctx, json!({ "path": ext_str }))
            .await
            .unwrap();
        assert!(out.text.contains("outside"), "{}", out.text);
    }

    #[tokio::test]
    async fn binary_file_is_rejected_clearly() {
        let dir = TempDir::new();
        std::fs::write(dir.path().join("bin"), [0u8, 1, 2, 3]).unwrap();
        let (ctx, _ws) = ctx_for(&dir);

        let err = ReadFile
            .run(&ctx, json!({ "path": "bin" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("binary"));
    }

    #[tokio::test]
    async fn an_image_comes_back_under_its_name_with_its_size_and_meta() {
        let dir = TempDir::new();
        std::fs::write(
            dir.path().join("shot.png"),
            crate::picture::tests::png(64, 48),
        )
        .unwrap();
        let (ctx, _ws) = ctx_for(&dir);

        let out = ReadFile
            .run(&ctx, json!({ "path": "shot.png" }))
            .await
            .unwrap();
        assert_eq!(out.text, "shot.png: 64×48");
        assert_eq!(out.pictures.len(), 1);
        assert_eq!(out.pictures[0].0, "shot.png");
        assert_eq!(out.pictures[0].1.media_type, "image/png");
        assert_eq!(out.meta.pictures, vec!["shot.png".to_string()]);
    }

    #[tokio::test]
    async fn a_scaled_image_says_what_it_was() {
        let dir = TempDir::new();
        std::fs::write(
            dir.path().join("wide.png"),
            crate::picture::tests::png(3_136, 100),
        )
        .unwrap();
        let (ctx, _ws) = ctx_for(&dir);

        let out = ReadFile
            .run(&ctx, json!({ "path": "wide.png" }))
            .await
            .unwrap();
        // Coordinates the model reads off the image are of the scaled one,
        // and it has to know that to say anything about the original.
        assert_eq!(out.text, "wide.png: 1568×50, scaled down from 3136×100");
    }

    #[tokio::test]
    async fn a_model_that_cannot_see_is_told_so_instead_of_shown_nothing() {
        let dir = TempDir::new();
        std::fs::write(
            dir.path().join("shot.png"),
            crate::picture::tests::png(8, 8),
        )
        .unwrap();
        let (mut ctx, _ws) = ctx_for(&dir);
        ctx.vision = false;

        let err = ReadFile
            .run(&ctx, json!({ "path": "shot.png" }))
            .await
            .unwrap_err();
        assert!(err.for_model().contains("does not accept images"));
    }

    #[tokio::test]
    async fn missing_file_is_clear_refusal() {
        let dir = TempDir::new();
        let (ctx, _ws) = ctx_for(&dir);

        let err = ReadFile
            .run(&ctx, json!({ "path": "no-such.rs" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("not found"));
    }

    #[tokio::test]
    async fn a_pdf_is_read_as_text_by_page() {
        let dir = TempDir::new();
        std::fs::write(
            dir.path().join("spec.pdf"),
            crate::tool::pdf::tests::pdf(&["The first page says hello", "The second one says bye"]),
        )
        .unwrap();
        let (ctx, _ws) = ctx_for(&dir);

        let out = ReadFile
            .run(&ctx, json!({ "path": "spec.pdf" }))
            .await
            .unwrap();
        assert!(out.text.contains("--- page 1 of 2 ---"), "{}", out.text);
        assert!(out.text.contains("says bye"), "{}", out.text);
        assert_eq!(out.meta.items, Some(2));

        let one = ReadFile
            .run(&ctx, json!({ "path": "spec.pdf", "pages": "2" }))
            .await
            .unwrap();
        assert!(!one.text.contains("hello"));
        assert!(one.text.contains("[1 of 2 pages shown]"), "{}", one.text);
        assert!(one.meta.truncated);
    }

    #[tokio::test]
    async fn a_word_document_comes_back_as_its_text_and_its_pictures() {
        let dir = TempDir::new();
        let picture = crate::picture::tests::png(8, 8);
        let document = crate::office::tests::package_binary(&[
            (
                "word/document.xml",
                br#"<w:document><w:body><w:p><w:r><w:t>Quarterly report</w:t></w:r></w:p></w:body></w:document>"#,
            ),
            ("word/media/image1.png", &picture),
        ]);
        std::fs::write(dir.path().join("report.docx"), document).unwrap();
        let (ctx, _ws) = ctx_for(&dir);

        let out = ReadFile
            .run(&ctx, json!({ "path": "report.docx" }))
            .await
            .unwrap();
        assert!(out.text.contains("Word document"), "{}", out.text);
        assert!(out.text.contains("Quarterly report"), "{}", out.text);
        assert!(out.text.contains("1 picture(s) embedded"), "{}", out.text);
        assert_eq!(out.pictures.len(), 1);
        assert_eq!(out.pictures[0].0, "report.docx · image1.png");
    }

    #[tokio::test]
    async fn a_notebook_is_read_as_cells_and_can_then_be_edited() {
        let dir = TempDir::new();
        let path = dir.write(
            "a.ipynb",
            r#"{"cells":[{"cell_type":"code","id":"c1","metadata":{},"outputs":[],"source":["x = 1"]}],"metadata":{},"nbformat":4,"nbformat_minor":5}"#,
        );
        let (ctx, ws) = ctx_for(&dir);

        let out = ReadFile
            .run(&ctx, json!({ "path": "a.ipynb" }))
            .await
            .unwrap();
        assert!(
            out.text.starts_with("[cell 1 · code · id c1]\nx = 1\n"),
            "{}",
            out.text
        );
        assert_eq!(out.meta.items, Some(1));
        assert!(ws.was_read(&path));
    }

    #[tokio::test]
    async fn huge_limit_with_offset_does_not_overflow_or_panic() {
        let dir = TempDir::new();
        dir.write("a.txt", "1\n2\n3\n");
        let (ctx, _ws) = ctx_for(&dir);

        let out = ReadFile
            .run(&ctx, json!({ "path": "a.txt", "offset": 2, "limit": u64::MAX }))
            .await
            .unwrap();
        assert!(out.text.contains("2\t2"), "{}", out.text);
        assert!(out.text.contains("3\t3"), "{}", out.text);
    }
}

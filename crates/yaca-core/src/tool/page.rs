//! A fetched body turned into text the model can read.
//!
//! Split off from `web_fetch` because nothing here touches a socket: this is a
//! pure function of bytes plus a `Content-Type`, which is what lets it be
//! tested without a server at all. What is left in the tool is the network.

use std::sync::OnceLock;

use regex::Regex;

use super::net::decode_html_entities;
use crate::error::ToolError;

/// How much of a page the model is given.
///
/// Kept lean so multi-page research (`WebSearch` + parallel `WebFetch`) does
/// not exhaust small and medium context windows in a couple of steps.
pub(crate) const MODEL_OUTPUT_MAX_BYTES: usize = 24_000;

/// Tags whose text is furniture rather than content.
///
/// Dropped before conversion, not after: once a sidebar is Markdown it is
/// indistinguishable from the article, and the model pays for it in tokens.
const SKIP_TAGS: &[&str] = &[
    "script", "style", "noscript", "nav", "header", "footer", "aside", "form", "svg", "template",
    "iframe", "object", "embed", "dialog",
];

/// A body that turned out not to be text at all.
const NOT_TEXT: &str = "not text";

#[derive(Debug)]
pub(crate) struct Rendered {
    /// Markdown for HTML, the body as it came for everything else. Already cut
    /// to [`MODEL_OUTPUT_MAX_BYTES`]; the feed and the model see this same
    /// string, and only the untrusted-content header on top differs.
    pub text: String,
    /// Characters the page had before the cut.
    pub chars: usize,
    pub truncated: bool,
}

/// The media type without its parameters: `text/html; charset=utf-8` → `text/html`.
pub(crate) fn mime(content_type: &str) -> &str {
    content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .trim_end_matches('/')
}

enum Kind {
    Html,
    Text,
}

/// What to do with this media type, or `None` if there is nothing to do.
///
/// An empty type is sniffed rather than refused: servers that hand-roll their
/// responses leave the header off, and refusing a page that is plainly HTML
/// would be a lie about why it failed.
fn kind_of(content_type: &str, body: &[u8]) -> Option<Kind> {
    let mime = mime(content_type).to_ascii_lowercase();

    if mime.is_empty() {
        return Some(if looks_like_html(body) {
            Kind::Html
        } else {
            Kind::Text
        });
    }

    if mime == "text/html" || mime == "application/xhtml+xml" {
        return Some(Kind::Html);
    }

    let textual = mime.starts_with("text/")
        || mime.ends_with("+json")
        || mime.ends_with("+xml")
        || matches!(
            mime.as_str(),
            "application/json" | "application/xml" | "application/javascript"
        );

    textual.then_some(Kind::Text)
}

fn looks_like_html(body: &[u8]) -> bool {
    let head = &body[..body.len().min(1024)];
    let head = String::from_utf8_lossy(head).to_ascii_lowercase();
    let head = head.trim_start();
    head.starts_with("<!doctype html") || head.starts_with("<html")
}

/// Bytes to a `String` using the charset the server declared, falling back to
/// HTML `<meta charset>` sniffing when the header omits it, and finally UTF-8.
fn decode(bytes: &[u8], content_type: &str) -> String {
    let label = content_type
        .split(';')
        .skip(1)
        .filter_map(|param| param.split_once('='))
        .find(|(key, _)| key.trim().eq_ignore_ascii_case("charset"))
        .map(|(_, value)| value.trim().trim_matches('"').to_string())
        .or_else(|| sniff_html_charset(bytes));

    let encoding = label
        .as_deref()
        .and_then(|l| encoding_rs::Encoding::for_label(l.as_bytes()))
        .unwrap_or(encoding_rs::UTF_8);

    encoding.decode(bytes).0.into_owned()
}

fn sniff_html_charset(bytes: &[u8]) -> Option<String> {
    static META_CHARSET: OnceLock<Regex> = OnceLock::new();
    let re = META_CHARSET.get_or_init(|| {
        Regex::new(r#"(?i)<meta[^>]+charset\s*=\s*["']?([a-zA-Z0-9._-]+)"#)
            .expect("valid meta charset regex")
    });
    let head = &bytes[..bytes.len().min(2048)];
    let head = String::from_utf8_lossy(head);
    re.captures(&head).map(|c| c[1].to_string())
}

#[derive(Debug, Default, PartialEq, Eq)]
struct PageMeta {
    title: Option<String>,
    author: Option<String>,
    date: Option<String>,
}

impl PageMeta {
    fn format_header(&self) -> String {
        let mut lines = Vec::new();
        if let Some(title) = &self.title {
            lines.push(format!("Title: {title}"));
        }
        if let Some(author) = &self.author {
            lines.push(format!("Author: {author}"));
        }
        if let Some(date) = &self.date {
            lines.push(format!("Date: {date}"));
        }
        lines.join("\n")
    }
}

fn clean_inline(raw: &str) -> Option<String> {
    let decoded = decode_html_entities(raw);
    let collapsed: String = decoded.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = collapsed.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn extract_meta(html: &str) -> PageMeta {
    static TITLE_RE: OnceLock<Regex> = OnceLock::new();
    static META_TAG_RE: OnceLock<Regex> = OnceLock::new();
    static ATTR_RE: OnceLock<Regex> = OnceLock::new();
    static TIME_RE: OnceLock<Regex> = OnceLock::new();

    let title_re = TITLE_RE
        .get_or_init(|| Regex::new(r"(?is)<title[^>]*>(.*?)</title>").expect("valid title regex"));
    let meta_tag_re = META_TAG_RE
        .get_or_init(|| Regex::new(r"(?is)<meta\b[^>]*>").expect("valid meta tag regex"));
    let attr_re = ATTR_RE.get_or_init(|| {
        Regex::new(r#"(?is)([a-zA-Z0-9_:-]+)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+))"#)
            .expect("valid attr regex")
    });
    let time_re = TIME_RE.get_or_init(|| {
        Regex::new(r#"(?is)<time\b[^>]*datetime\s*=\s*(?:"([^"]+)"|'([^']+)')"#)
            .expect("valid time regex")
    });

    let mut meta = PageMeta::default();
    if let Some(cap) = title_re.captures(html) {
        meta.title = clean_inline(&cap[1]);
    }

    for tag in meta_tag_re.find_iter(html) {
        let mut key: Option<String> = None;
        let mut content: Option<String> = None;
        for cap in attr_re.captures_iter(tag.as_str()) {
            let name = cap[1].to_ascii_lowercase();
            let val = cap
                .get(2)
                .or_else(|| cap.get(3))
                .or_else(|| cap.get(4))
                .map(|m| m.as_str())
                .unwrap_or_default();
            if name == "name" || name == "property" || name == "itemprop" {
                key = Some(val.trim().to_ascii_lowercase());
            } else if name == "content" {
                content = Some(val.to_string());
            }
        }
        let (Some(k), Some(v)) = (key, content) else {
            continue;
        };
        let Some(clean) = clean_inline(&v) else {
            continue;
        };
        match k.as_str() {
            "og:title" | "twitter:title" if meta.title.is_none() => meta.title = Some(clean),
            "author" | "article:author" | "dc.creator" | "parsely-author"
                if meta.author.is_none() =>
            {
                meta.author = Some(clean);
            }
            "article:published_time"
            | "datepublished"
            | "pubdate"
            | "publish-date"
            | "date"
            | "dc.date"
            | "dc.date.issued"
            | "article:modified_time"
            | "og:updated_time"
                if meta.date.is_none() =>
            {
                meta.date = Some(clean);
            }
            _ => {}
        }
    }

    if meta.date.is_none() {
        if let Some(cap) = time_re.captures(html) {
            let raw = cap.get(1).or_else(|| cap.get(2)).map(|m| m.as_str());
            if let Some(raw) = raw {
                meta.date = clean_inline(raw);
            }
        }
    }

    meta
}

/// Strips HTML comments and elements explicitly hidden from visual rendering
/// (`hidden`, `aria-hidden="true"`, `style="...display:none..."`,
/// `visibility:hidden`) before HTML-to-Markdown conversion.
fn strip_hidden_html(html: &str) -> String {
    static COMMENT_RE: OnceLock<Regex> = OnceLock::new();
    let comment_re = COMMENT_RE
        .get_or_init(|| Regex::new(r"(?s)<!--.*?-->").expect("valid HTML comment regex"));

    let no_comments = comment_re.replace_all(html, "");
    let bytes = no_comments.as_bytes();
    let mut out = String::with_capacity(no_comments.len());
    let mut pos = 0usize;

    while pos < bytes.len() {
        let Some(rel_lt) = no_comments[pos..].find('<') else {
            out.push_str(&no_comments[pos..]);
            break;
        };
        let lt = pos + rel_lt;
        out.push_str(&no_comments[pos..lt]);

        let Some(gt) = find_tag_end(&no_comments, lt) else {
            out.push_str(&no_comments[lt..]);
            break;
        };
        let inner = no_comments[lt + 1..gt].trim();
        let after_tag = gt + 1;

        if inner.starts_with('/') || inner.starts_with('!') || inner.starts_with('?') {
            out.push_str(&no_comments[lt..after_tag]);
            pos = after_tag;
            continue;
        }

        let name_end = inner
            .find(|c: char| c.is_ascii_whitespace() || c == '/')
            .unwrap_or(inner.len());
        let tag_name = inner[..name_end].to_ascii_lowercase();
        let attrs = inner[name_end..].trim_end_matches('/').trim();

        if !tag_name.is_empty() && is_hidden_attrs(attrs) {
            let self_closing = inner.ends_with('/')
                || matches!(
                    tag_name.as_str(),
                    "img" | "input" | "br" | "hr" | "meta" | "link" | "source" | "wbr"
                );
            pos = if self_closing {
                after_tag
            } else {
                skip_matching_close(&no_comments, bytes, after_tag, &tag_name)
            };
        } else {
            out.push_str(&no_comments[lt..after_tag]);
            pos = after_tag;
        }
    }

    out
}

/// Finds the closing `>` of an HTML tag starting at `lt`, ignoring `>` inside quotes.
fn find_tag_end(html: &str, lt: usize) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (offset, b) in html.as_bytes()[lt + 1..].iter().copied().enumerate() {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(lt + 1 + offset),
            None => {}
        }
    }
    None
}

/// Inspects parsed HTML tag attributes to detect hidden elements without false
/// positives on words like `hidden` inside `class="..."`.
fn is_hidden_attrs(attrs: &str) -> bool {
    let bytes = attrs.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let name_start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' {
            i += 1;
        }
        let name = attrs[name_start..i].to_ascii_lowercase();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut value: Option<&str> = None;
        if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let q = bytes[i];
                i += 1;
                let val_start = i;
                while i < bytes.len() && bytes[i] != q {
                    i += 1;
                }
                value = Some(&attrs[val_start..i]);
                if i < bytes.len() {
                    i += 1;
                }
            } else {
                let val_start = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                value = Some(&attrs[val_start..i]);
            }
        }

        match name.as_str() {
            // `hidden=""`, bare `hidden`, `hidden="hidden"`, `hidden="until-found"` all hide.
            "hidden" if value.is_none_or(|v| !v.eq_ignore_ascii_case("false")) => {
                return true;
            }
            "aria-hidden" if value.is_some_and(|v| v.trim().eq_ignore_ascii_case("true")) => {
                return true;
            }
            "style" => {
                if let Some(style) = value {
                    let compact: String = style
                        .chars()
                        .filter(|c| !c.is_ascii_whitespace())
                        .collect::<String>()
                        .to_ascii_lowercase();
                    if compact.contains("display:none") || compact.contains("visibility:hidden") {
                        return true;
                    }
                }
            }
            _ => {}
        }
    }
    false
}

fn skip_matching_close(html: &str, bytes: &[u8], mut cursor: usize, tag_name: &str) -> usize {
    let mut depth = 1usize;
    let len = bytes.len();
    while cursor < len {
        let Some(rel_lt) = html[cursor..].find('<') else {
            return len;
        };
        let lt = cursor + rel_lt;
        let Some(rel_gt) = html[lt..].find('>') else {
            return len;
        };
        let gt = lt + rel_gt;
        let inner = html[lt + 1..gt].trim();
        cursor = gt + 1;

        if let Some(close) = inner.strip_prefix('/') {
            let name = close
                .split(|c: char| c.is_ascii_whitespace() || c == '/')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            if name == tag_name {
                depth -= 1;
                if depth == 0 {
                    return cursor;
                }
            }
        } else if !inner.starts_with('!') && !inner.ends_with('/') {
            let name = inner
                .split(|c: char| c.is_ascii_whitespace() || c == '/')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            if name == tag_name {
                depth += 1;
            }
        }
    }
    len
}

/// The whole pipeline: decode, extract metadata, clean hidden elements, convert, cut.
pub(crate) fn render(bytes: &[u8], content_type: &str) -> Result<Rendered, ToolError> {
    render_with_limit(bytes, content_type, MODEL_OUTPUT_MAX_BYTES)
}

pub(crate) fn render_with_limit(
    bytes: &[u8],
    content_type: &str,
    max_bytes: usize,
) -> Result<Rendered, ToolError> {
    let kind = kind_of(content_type, bytes)
        .ok_or_else(|| ToolError::failed(format!("{NOT_TEXT}: {}", mime(content_type))))?;

    let decoded = decode(bytes, content_type);

    let text = match kind {
        Kind::Text => decoded,
        Kind::Html => {
            let meta = extract_meta(&decoded);
            let cleaned = strip_hidden_html(&decoded);
            let body = htmd::HtmlToMarkdown::builder()
                .skip_tags(SKIP_TAGS.to_vec())
                .build()
                .convert(&cleaned)
                .map_err(|e| ToolError::failed(format!("failed to parse HTML: {e}")))?;
            let body = decode_html_entities(body.trim());
            let header = meta.format_header();
            if header.is_empty() {
                body
            } else if body.is_empty() {
                header
            } else {
                format!("{header}\n\n{body}")
            }
        }
    };
    let text = text.trim().to_string();

    Ok(cut(text, max_bytes))
}

/// Head of the page plus a note about what was dropped.
///
/// Head and not head-and-tail the way command output is cut: a log says what
/// happened last, a page says what it is about first, and its tail is a
/// colophon.
fn cut(text: String, max_bytes: usize) -> Rendered {
    let chars = text.chars().count();
    if text.len() <= max_bytes {
        return Rendered {
            text,
            chars,
            truncated: false,
        };
    }

    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    // Back off to a line break so the cut does not land inside a fenced block
    // or a table row, where half a line reads as broken Markdown rather than
    // as a page that continues.
    if let Some(newline) = text[..end].rfind('\n') {
        end = newline;
    }

    let head = &text[..end];
    let shown = head.chars().count();
    Rendered {
        text: format!(
            "{head}\n\n[… page truncated: showing {shown} of {chars} characters (truncated, {chars} chars total) …]"
        ),
        chars,
        truncated: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn html(body: &str) -> Rendered {
        render(body.as_bytes(), "text/html; charset=utf-8").unwrap()
    }

    #[test]
    fn furniture_does_not_reach_the_model() {
        let page = html(
            "<html><body>\
             <nav><a href='/x'>Home</a></nav>\
             <script>alert(1)</script>\
             <style>body{color:red}</style>\
             <h1>Title</h1><p>Article body.</p>\
             <footer>© 2026</footer>\
             </body></html>",
        );

        assert!(page.text.contains("# Title"));
        assert!(page.text.contains("Article body."));
        for gone in ["Home", "alert", "color:red", "© 2026"] {
            assert!(!page.text.contains(gone), "{gone} remained in text");
        }
    }

    #[test]
    fn code_blocks_survive_the_conversion() {
        // The whole reason for fetching documentation.
        let page = html("<pre><code class=\"language-rust\">let x = 1;</code></pre>");
        assert!(page.text.contains("let x = 1;"), "{}", page.text);
        assert!(page.text.contains("```"), "{}", page.text);
    }

    #[test]
    fn json_comes_back_untouched() {
        let body = br#"{"name":"htmd","version":"0.5.5"}"#;
        let page = render(body, "application/json").unwrap();
        assert_eq!(page.text, r#"{"name":"htmd","version":"0.5.5"}"#);
        assert!(!page.truncated);
    }

    #[test]
    fn a_declared_charset_is_honoured() {
        // "Café" in windows-1252. Decoded as UTF-8 it would be mojibake, and
        // mojibake in the feed is the interface lying about the page (§0).
        let body: &[u8] = &[b'C', b'a', b'f', 0xE9];
        let page = render(body, "text/plain; charset=windows-1252").unwrap();
        assert_eq!(page.text, "Café");
    }

    #[test]
    fn an_unknown_charset_falls_back_to_utf8() {
        let page = render("Hello".as_bytes(), "text/plain; charset=x-made-up").unwrap();
        assert_eq!(page.text, "Hello");
    }

    #[test]
    fn binary_is_refused_by_its_type() {
        let err = render(&[0x89, b'P', b'N', b'G'], "image/png").unwrap_err();
        assert!(err.to_string().contains(NOT_TEXT));
        assert!(err.to_string().contains("image/png"));

        // PDF is not supported either, and says so by its type rather than by
        // arriving as a page of binary noise.
        let err = render(b"%PDF-1.7", "application/pdf").unwrap_err();
        assert!(err.to_string().contains(NOT_TEXT));
    }

    #[test]
    fn a_missing_type_is_sniffed() {
        let page = render(b"<html><body><h1>Hi</h1></body></html>", "").unwrap();
        assert_eq!(page.text, "# Hi");

        let page = render(b"just words", "").unwrap();
        assert_eq!(page.text, "just words");
    }

    #[test]
    fn a_long_page_is_cut_at_a_line_with_a_note() {
        let line = "a line of text that takes up some space on each row\n";
        let body = line.repeat(4_000);
        let chars = body.trim().chars().count();
        assert!(body.len() > MODEL_OUTPUT_MAX_BYTES);

        let page = render(body.as_bytes(), "text/plain").unwrap();
        assert!(page.truncated);
        assert_eq!(page.chars, chars);
        assert!(page.text.len() < MODEL_OUTPUT_MAX_BYTES + 200);
        assert!(page.text.contains(&format!("of {chars} characters")));
        // The cut lands on a line break, not inside a word.
        let head = page.text.split("\n\n[…").next().unwrap();
        assert!(head.ends_with("row"), "cut in the middle of a line");
    }

    #[test]
    fn a_short_page_carries_no_note() {
        let page = render(b"two words", "text/plain").unwrap();
        assert!(!page.truncated);
        assert_eq!(page.chars, 9);
        assert!(!page.text.contains("truncated"));
    }

    #[test]
    fn the_media_type_loses_its_parameters() {
        assert_eq!(mime("text/html; charset=utf-8"), "text/html");
        assert_eq!(mime("text/html"), "text/html");
        assert_eq!(mime(""), "");
    }

    #[test]
    fn hidden_elements_and_comments_are_stripped_while_visible_classes_stay() {
        let page = html(
            r#"<html><body>
            <!-- secret comment -->
            <div hidden>Should vanish</div>
            <span aria-hidden="true">Icon noise</span>
            <p style="color: red; display: none;">Hidden prompt injection</p>
            <div style="visibility: hidden"><div>Nested hidden</div></div>
            <div class="card hidden-note">Visible content &amp; details</div>
            </body></html>"#,
        );
        assert!(page.text.contains("Visible content & details"), "{}", page.text);
        for gone in [
            "secret comment",
            "Should vanish",
            "Icon noise",
            "Hidden prompt injection",
            "Nested hidden",
        ] {
            assert!(!page.text.contains(gone), "{gone} remained in {}", page.text);
        }
    }

    #[test]
    fn title_author_and_date_metadata_are_prepended_when_present() {
        let page = html(
            r#"<html><head>
            <title>Rust 1.85 &amp; Edition 2024</title>
            <meta name="author" content="Rust Release Team">
            <meta property="article:published_time" content="2025-02-20">
            </head><body><p>Async closures stabilized.</p></body></html>"#,
        );
        assert!(page.text.contains("Title: Rust 1.85 & Edition 2024"), "{}", page.text);
        assert!(page.text.contains("Author: Rust Release Team"), "{}", page.text);
        assert!(page.text.contains("Date: 2025-02-20"), "{}", page.text);
        assert!(page.text.contains("Async closures stabilized."), "{}", page.text);
    }

    #[test]
    fn truncation_note_includes_total_char_marker() {
        let body = "line of content\n".repeat(3_000);
        let chars = body.trim().chars().count();
        let page = render(body.as_bytes(), "text/plain").unwrap();
        assert!(page.truncated);
        assert!(
            page.text.contains(&format!("(truncated, {chars} chars total)")),
            "{}",
            page.text
        );
    }
}

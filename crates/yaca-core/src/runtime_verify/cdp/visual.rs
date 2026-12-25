//! Pure Rust visual QA helpers using the workspace `image` crate:
//! - Set-of-Mark (`[eN]`) overlay annotations
//! - Multi-viewport/theme Contact Sheet grid stitching
//! - Before / After side-by-side comparison with pixel diff highlights

use std::io::Cursor;

use image::imageops::FilterType;
use image::{ImageFormat, Rgba, RgbaImage};

use super::a11y::ElementRef;

const TEAL: Rgba<u8> = Rgba([15, 107, 106, 255]);
const WHITE: Rgba<u8> = Rgba([255, 255, 255, 255]);
const DARK_BG: Rgba<u8> = Rgba([27, 32, 36, 255]);
const DIFF_RED: Rgba<u8> = Rgba([160, 48, 42, 255]);
const SHEET_BG: Rgba<u8> = Rgba([243, 244, 241, 255]);

/// Draws `[eN]` badges and thin bounding boxes over interactive elements.
pub fn render_som(png_bytes: &[u8], refs: &[ElementRef]) -> Result<Vec<u8>, String> {
    let mut img = image::load_from_memory(png_bytes)
        .map_err(|e| format!("decode png failed: {e}"))?
        .to_rgba8();
    let (iw, ih) = img.dimensions();

    for el in refs {
        if !el.interactive {
            continue;
        }
        let Some([x, y, w, h]) = el.bbox else {
            continue;
        };
        if w < 4.0 || h < 4.0 {
            continue;
        }
        let x0 = (x.max(0.0) as u32).min(iw.saturating_sub(1));
        let y0 = (y.max(0.0) as u32).min(ih.saturating_sub(1));
        let x1 = ((x + w).max(0.0) as u32).min(iw.saturating_sub(1));
        let y1 = ((y + h).max(0.0) as u32).min(ih.saturating_sub(1));
        draw_rect_outline(&mut img, x0, y0, x1, y1, TEAL);

        let label = format!("[{}]", el.ref_id);
        let badge_w = (label.len() as u32 * 6 + 6).min(iw.saturating_sub(x0));
        let badge_h = 11u32;
        let by = y0.saturating_sub(badge_h);
        fill_rect(&mut img, x0, by, badge_w, badge_h, TEAL);
        draw_text(&mut img, x0 + 3, by + 2, &label, WHITE);
    }

    encode_png(&img)
}

/// Stitches labeled PNG captures into a single 2-column grid contact sheet.
pub fn render_contact_sheet(tiles: &[(String, Vec<u8>)]) -> Result<Vec<u8>, String> {
    if tiles.is_empty() {
        return Err("cannot render an empty contact sheet".into());
    }
    let cols = if tiles.len() == 1 { 1 } else { 2 };
    let rows = tiles.len().div_ceil(cols);
    let tile_w = 720u32;
    let tile_h = 460u32;
    let header_h = 22u32;
    let pad = 12u32;

    let total_w = cols as u32 * tile_w + (cols as u32 + 1) * pad;
    let total_h = rows as u32 * (tile_h + header_h) + (rows as u32 + 1) * pad;
    let mut canvas = RgbaImage::from_pixel(total_w, total_h, SHEET_BG);

    for (idx, (label, bytes)) in tiles.iter().enumerate() {
        let col = (idx % cols) as u32;
        let row = (idx / cols) as u32;
        let tx = pad + col * (tile_w + pad);
        let ty = pad + row * (tile_h + header_h + pad);

        fill_rect(&mut canvas, tx, ty, tile_w, header_h, DARK_BG);
        draw_text(&mut canvas, tx + 8, ty + 7, label, WHITE);

        let decoded = image::load_from_memory(bytes)
            .map_err(|e| format!("decode tile `{label}` failed: {e}"))?
            .resize(tile_w, tile_h, FilterType::Triangle)
            .to_rgba8();
        let ox = tx + (tile_w.saturating_sub(decoded.width())) / 2;
        let oy = ty + header_h + (tile_h.saturating_sub(decoded.height())) / 2;
        image::imageops::overlay(&mut canvas, &decoded, i64::from(ox), i64::from(oy));
    }

    encode_png(&canvas)
}

/// Renders a 3-pane `[Before | After | Pixel Diff]` comparison PNG and returns
/// `(png_bytes, changed_percent)`.
pub fn render_before_after_diff(
    before_png: &[u8],
    after_png: &[u8],
    label: &str,
) -> Result<(Vec<u8>, f32), String> {
    let before = image::load_from_memory(before_png)
        .map_err(|e| format!("decode before png failed: {e}"))?
        .to_rgba8();
    let after = image::load_from_memory(after_png)
        .map_err(|e| format!("decode after png failed: {e}"))?
        .to_rgba8();

    let w = before.width().max(after.width()).min(1_280);
    let h = before.height().max(after.height()).min(900);
    let b_resized = image::imageops::resize(&before, w, h, FilterType::Nearest);
    let a_resized = image::imageops::resize(&after, w, h, FilterType::Nearest);

    let mut diff_img = RgbaImage::new(w, h);
    let mut changed = 0u64;
    let total = u64::from(w) * u64::from(h);
    for y in 0..h {
        for x in 0..w {
            let pb = b_resized.get_pixel(x, y);
            let pa = a_resized.get_pixel(x, y);
            let delta = pb[0].abs_diff(pa[0]) as u16
                + pb[1].abs_diff(pa[1]) as u16
                + pb[2].abs_diff(pa[2]) as u16;
            if delta > 24 {
                changed += 1;
                diff_img.put_pixel(x, y, DIFF_RED);
            } else {
                // Muted grayscale background so changed pixels stand out clearly.
                let luma = ((u16::from(pa[0]) * 3 + u16::from(pa[1]) * 6 + u16::from(pa[2])) / 10) as u8;
                let soft = luma / 2 + 120;
                diff_img.put_pixel(x, y, Rgba([soft, soft, soft, 255]));
            }
        }
    }
    let pct = if total == 0 {
        0.0
    } else {
        (changed as f32 / total as f32) * 100.0
    };

    let pane_w = (w).min(600);
    let pane_h = ((h as f32) * (pane_w as f32 / w.max(1) as f32)).round() as u32;
    let header_h = 22u32;
    let pad = 8u32;
    let out_w = pane_w * 3 + pad * 4;
    let out_h = pane_h + header_h + pad * 2;
    let mut canvas = RgbaImage::from_pixel(out_w, out_h, SHEET_BG);

    let panes = [
        (format!("BEFORE - {label}"), b_resized),
        (format!("AFTER - {label}"), a_resized),
        (format!("DIFF ({pct:.2}%)"), diff_img),
    ];
    for (idx, (title, pane)) in panes.into_iter().enumerate() {
        let px = pad + idx as u32 * (pane_w + pad);
        fill_rect(&mut canvas, px, pad, pane_w, header_h, DARK_BG);
        draw_text(&mut canvas, px + 6, pad + 7, &title, WHITE);
        let scaled = image::imageops::resize(&pane, pane_w, pane_h, FilterType::Triangle);
        image::imageops::overlay(&mut canvas, &scaled, i64::from(px), i64::from(pad + header_h));
    }

    Ok((encode_png(&canvas)?, pct))
}

fn encode_png(img: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png)
        .map_err(|e| format!("encode png failed: {e}"))?;
    Ok(out.into_inner())
}

fn fill_rect(img: &mut RgbaImage, x: u32, y: u32, w: u32, h: u32, color: Rgba<u8>) {
    let (iw, ih) = img.dimensions();
    for dy in 0..h {
        let py = y + dy;
        if py >= ih {
            break;
        }
        for dx in 0..w {
            let px = x + dx;
            if px >= iw {
                break;
            }
            img.put_pixel(px, py, color);
        }
    }
}

fn draw_rect_outline(
    img: &mut RgbaImage,
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
    color: Rgba<u8>,
) {
    let (iw, ih) = img.dimensions();
    for x in x0..=x1.min(iw.saturating_sub(1)) {
        if y0 < ih {
            img.put_pixel(x, y0, color);
        }
        if y1 < ih {
            img.put_pixel(x, y1, color);
        }
    }
    for y in y0..=y1.min(ih.saturating_sub(1)) {
        if x0 < iw {
            img.put_pixel(x0, y, color);
        }
        if x1 < iw {
            img.put_pixel(x1, y, color);
        }
    }
}

/// Minimal built-in 5×7 bitmap font for crisp zero-dependency labels.
fn draw_text(img: &mut RgbaImage, mut x: u32, y: u32, text: &str, color: Rgba<u8>) {
    let (iw, ih) = img.dimensions();
    for ch in text.chars() {
        let glyph = glyph_5x7(ch.to_ascii_uppercase());
        for (row_idx, row) in glyph.iter().enumerate() {
            let py = y + row_idx as u32;
            if py >= ih {
                break;
            }
            for col in 0..5u32 {
                if (row >> (4 - col)) & 1 == 1 {
                    let px = x + col;
                    if px < iw {
                        img.put_pixel(px, py, color);
                    }
                }
            }
        }
        x += 6;
        if x + 5 >= iw {
            break;
        }
    }
}

fn glyph_5x7(c: char) -> [u8; 7] {
    match c {
        'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        'D' => [0b11100, 0b10010, 0b10001, 0b10001, 0b10001, 0b10010, 0b11100],
        'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01110],
        'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b10010, 0b10010, 0b01100],
        'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        'N' => [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001],
        'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
        'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001],
        'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
        '0' => [0b01110, 0b10011, 0b10101, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
        '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b01110, 0b10000, 0b11110, 0b10001, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b11100],
        '[' => [0b01110, 0b01000, 0b01000, 0b01000, 0b01000, 0b01000, 0b01110],
        ']' => [0b01110, 0b00010, 0b00010, 0b00010, 0b00010, 0b00010, 0b01110],
        '(' => [0b00100, 0b01000, 0b01000, 0b01000, 0b01000, 0b01000, 0b00100],
        ')' => [0b00100, 0b00010, 0b00010, 0b00010, 0b00010, 0b00010, 0b00100],
        '-' => [0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000],
        '/' => [0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000],
        '.' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100],
        ':' => [0b00000, 0b01100, 0b01100, 0b00000, 0b01100, 0b01100, 0b00000],
        '%' => [0b11001, 0b11010, 0b00010, 0b00100, 0b01000, 0b01011, 0b10011],
        '_' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b11111],
        _ => [0; 7],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid_png(w: u32, h: u32, color: Rgba<u8>) -> Vec<u8> {
        encode_png(&RgbaImage::from_pixel(w, h, color)).unwrap()
    }

    #[test]
    fn renders_som_contact_sheet_and_before_after_diff() {
        let white = solid_png(200, 120, WHITE);
        let modified = {
            let mut img = RgbaImage::from_pixel(200, 120, WHITE);
            fill_rect(&mut img, 20, 20, 50, 50, TEAL);
            encode_png(&img).unwrap()
        };

        let refs = vec![ElementRef {
            ref_id: "e1".into(),
            backend_dom_node_id: Some(1),
            role: "button".into(),
            name: "Save".into(),
            value: None,
            disabled: false,
            interactive: true,
            bbox: Some([20.0, 20.0, 60.0, 30.0]),
        }];
        let som = render_som(&white, &refs).unwrap();
        assert!(image::load_from_memory(&som).is_ok());

        let sheet = render_contact_sheet(&[
            ("1440x900 light".into(), white.clone()),
            ("390x844 dark".into(), modified.clone()),
        ])
        .unwrap();
        let sheet_img = image::load_from_memory(&sheet).unwrap();
        assert!(sheet_img.width() > 1_000);

        let (diff_png, pct) = render_before_after_diff(&white, &modified, "/").unwrap();
        assert!(image::load_from_memory(&diff_png).is_ok());
        assert!(pct > 5.0 && pct < 20.0, "pct={pct}");
    }
}

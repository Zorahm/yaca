/**
 * Hardened HTML sandbox helper for preview iframes (`HtmlPreview`, `NotebookPreview`, `ArtifactPanel`).
 *
 * The iframe uses `sandbox="allow-scripts"` WITHOUT `allow-same-origin` so it runs in an
 * opaque origin with no access to parent DOM, cookies, storage, or Tauri IPC. This CSP blocks
 * external network requests, nested frames, workers, and form submissions while allowing inline
 * scripts/styles and embedded data/blob media.
 */

export const HTML_SANDBOX_CSP =
  "default-src 'none'; base-uri 'none'; form-action 'none'; object-src 'none'; frame-src 'none'; child-src 'none'; worker-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; media-src data: blob:; font-src data:; connect-src 'none'";

const CSP_META = `<meta http-equiv="Content-Security-Policy" content="${HTML_SANDBOX_CSP}">`;

/**
 * Injects the strict CSP `<meta>` tag at the earliest valid point in an HTML document
 * while preserving any leading `<!doctype html>` declaration for standards mode.
 */
export function buildSandboxedHtml(html: string): string {
  const headMatch = /<head\b[^>]*>/i.exec(html);
  if (headMatch && headMatch.index !== undefined) {
    const at = headMatch.index + headMatch[0].length;
    return `${html.slice(0, at)}${CSP_META}${html.slice(at)}`;
  }
  const htmlMatch = /<html\b[^>]*>/i.exec(html);
  if (htmlMatch && htmlMatch.index !== undefined) {
    const at = htmlMatch.index + htmlMatch[0].length;
    return `${html.slice(0, at)}<head>${CSP_META}</head>${html.slice(at)}`;
  }
  const doctypeMatch = /^\s*<!doctype\b[^>]*>/i.exec(html);
  if (doctypeMatch) {
    const at = doctypeMatch[0].length;
    return `${html.slice(0, at)}${CSP_META}${html.slice(at)}`;
  }
  return `<!doctype html>${CSP_META}${html}`;
}

/**
 * Safely encodes an SVG string into a `data:image/svg+xml;base64,...` URL.
 *
 * Rendering SVG via `<img src="data:image/svg+xml;...">` runs in image mode:
 * embedded scripts and external network loads are disabled by the browser.
 */
export function svgToDataUrl(svg: string): string | null {
  const trimmed = svg.trim();
  if (!trimmed.includes("<svg")) return null;
  const bytes = new TextEncoder().encode(svg);
  let binary = "";
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunk));
  }
  return `data:image/svg+xml;base64,${btoa(binary)}`;
}

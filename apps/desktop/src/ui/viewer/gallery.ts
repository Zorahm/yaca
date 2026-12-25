/**
 * All the pictures of the conversation in order — what the viewer and side panel page through.
 *
 * Both the user's and the model's: what the person attached, what the agent opened via `Read`
 * (or legacy `ReadImage`), and pictures a tool returned (a browser or desktop screenshot).
 * For paging there is no difference — it is one strip, and a picture the agent looked at in
 * answer to a screenshot stands right after the screenshot.
 */

import { flatRows, type Feed } from "../../core/feed";
import { sentImage, sentImagePath } from "../../core/sentImage";
import { pathKey } from "../fileActivity";

const IMAGE = /\.(png|jpe?g|jfif|gif|webp|bmp|ico|avif)$/i;

/**
 * Whether a path looks like a picture — by its extension.
 *
 * Used where the core cannot be asked yet (e.g. a running call or human attachments in the
 * feed). Completed calls carry byte-verified paths in `meta.pictures`.
 */
export function isImagePath(path: string): boolean {
  return IMAGE.test(path);
}

/** Canonical comparison key for deduplicating and locating paths in a gallery. */
function galleryKey(path: string): string {
  return sentImage(path) !== null ? path : pathKey(path);
}

export function findGalleryIndex(list: string[], path: string): number {
  const key = galleryKey(path);
  return list.findIndex((item) => galleryKey(item) === key);
}

/** Whether `path` was verified as a picture by a completed tool call or delivery in `feed`. */
export function isFeedImage(feed: Feed | null, path: string): boolean {
  if (feed === null) return false;
  const key = galleryKey(path);
  for (const block of feed.blocks) {
    if (block.kind === "sent" && block.file.mime.startsWith("image/")) {
      if (galleryKey(sentImagePath(block.file)) === key) return true;
    } else if (block.kind === "actions") {
      for (const row of flatRows(block.rows)) {
        if (row.state !== "done") continue;
        if (row.meta?.pictures?.some((pic) => galleryKey(pic) === key)) return true;
        if (row.tool === "ReadImage" && row.target && galleryKey(row.target) === key) return true;
      }
    }
  }
  return false;
}

export function galleryOf(feed: Feed | null): string[] {
  if (feed === null) return [];
  const out: string[] = [];
  const seen = new Set<string>();
  const add = (path: string, verified = false) => {
    // One path, one stop: a screenshot attached twice or spelled `./shot.png` vs `shot.png`
    // is the same file.
    if (!verified && sentImage(path) === null && !isImagePath(path)) return;
    const key = galleryKey(path);
    if (seen.has(key)) return;
    seen.add(key);
    out.push(path);
  };

  for (const block of feed.blocks) {
    if (block.kind === "human") {
      block.attachments.forEach((p) => add(p));
    } else if (block.kind === "sent" && block.file.mime.startsWith("image/")) {
      add(sentImagePath(block.file), true);
    } else if (block.kind === "actions") {
      for (const row of flatRows(block.rows)) {
        // Only what opened: a failed call has nothing to show.
        if (row.state !== "done") continue;
        // Byte-verified images from `Read`, browser/CU screenshots, or MCP tools.
        if (row.meta?.pictures?.length) {
          row.meta.pictures.forEach((p) => add(p, true));
        } else if (row.tool === "ReadImage" && row.target) {
          add(row.target);
        }
      }
    }
  }
  return out;
}

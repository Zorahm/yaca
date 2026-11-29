/**
 * Session diff view inside the File panel, with per-hunk revert buttons.
 *
 * Reuses `Diff` for each hunk so syntax highlighting, word-level spans, and
 * dual line-number gutters stay identical to the feed.
 */

import { ArrowCounterClockwise } from "@phosphor-icons/react";

import type { FileFact, Hunk, ViewSegment } from "../../core/client";
import { t } from "../../i18n";
import { Diff } from "../Diff";

export function FileDiffView({
  path,
  fact,
  segments,
  truncated,
  onRevertHunk,
}: {
  path: string;
  fact: FileFact;
  segments: ViewSegment[];
  truncated: boolean;
  onRevertHunk?: (hunkIndex: number) => void;
}) {
  const hunks: Hunk[] = [];
  for (const seg of segments) {
    if (seg.kind === "hunk") hunks.push(seg.hunk);
  }

  if (hunks.length === 0) {
    return <div className="panel-empty">{t("file.diff_empty")}</div>;
  }

  return (
    <div className="file-diff-list">
      {hunks.map((hunk, index) => {
        const added = hunk.lines.filter((l) => l.kind === "add").length;
        const removed = hunk.lines.filter((l) => l.kind === "del").length;
        return (
          <section className="file-hunk-card" key={`${hunk.oldStart}:${hunk.newStart}:${index}`}>
            <div className="file-hunk-head">
              <span className="file-hunk-range">
                @@ -{hunk.oldStart},{hunk.oldLines} +{hunk.newStart},{hunk.newLines} @@
              </span>
              <span className="file-hunk-counts">
                {added > 0 && <span className="delta-add">+{added}</span>}
                {removed > 0 && <span className="delta-del">−{removed}</span>}
              </span>
              {onRevertHunk && (
                <button
                  type="button"
                  className="btn btn-row file-hunk-revert"
                  onClick={() => onRevertHunk(index)}
                >
                  <ArrowCounterClockwise size={13} />
                  {t("file.revert_hunk")}
                </button>
              )}
            </div>
            <Diff
              diff={{ fact, hunks: [hunk], truncated: false }}
              path={path}
            />
          </section>
        );
      })}
      {truncated && <div className="diff-more">{t("file.truncated")}</div>}
    </div>
  );
}

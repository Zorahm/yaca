/**
 * Interactive tabular preview for CSV and TSV files (shared by FilePanel and ArtifactPanel).
 *
 * Supports column sorting (numeric-aware), live row filtering, row/column stats,
 * sticky headers, and 100-row pagination.
 */

import { CaretLeft, CaretRight, MagnifyingGlass, X } from "@phosphor-icons/react";
import { useMemo, useState } from "react";

import { t } from "../../../i18n";
import { parseCsv } from "../../sentCsv";

const PAGE_SIZE = 100;

export function TablePreview({
  text,
  delimiter = ",",
  truncated = false,
  onSwitchToCode,
}: {
  text: string;
  delimiter?: "," | "\t";
  truncated?: boolean;
  onSwitchToCode?: () => void;
}) {
  const [sort, setSort] = useState<{ column: number; descending: boolean } | null>(null);
  const [filter, setFilter] = useState("");
  const [page, setPage] = useState(0);

  const parsed = useMemo(() => {
    try {
      return { rows: parseCsv(text, delimiter), error: null };
    } catch (error) {
      return { rows: [], error: error instanceof Error ? error.message : String(error) };
    }
  }, [text, delimiter]);

  const header = parsed.rows[0] ?? [];
  const dataRows = useMemo(() => parsed.rows.slice(1), [parsed.rows]);

  const filteredRows = useMemo(() => {
    const needle = filter.trim().toLowerCase();
    if (!needle) return dataRows;
    return dataRows.filter((row) => row.some((cell) => cell.toLowerCase().includes(needle)));
  }, [dataRows, filter]);

  const sortedRows = useMemo(() => {
    if (!sort) return filteredRows;
    const copy = [...filteredRows];
    copy.sort(
      (a, b) =>
        (a[sort.column] ?? "").localeCompare(b[sort.column] ?? "", undefined, { numeric: true }) *
        (sort.descending ? -1 : 1),
    );
    return copy;
  }, [filteredRows, sort]);

  if (parsed.error) {
    return (
      <div className="panel-empty preview-empty-stack">
        <span role="alert" className="sent-error">
          {parsed.error}
        </span>
        {onSwitchToCode && (
          <button type="button" className="btn btn-small" onClick={onSwitchToCode}>
            {t("file.view_code")}
          </button>
        )}
      </div>
    );
  }

  if (parsed.rows.length === 0) {
    return <div className="panel-empty">{t("file.preview_empty")}</div>;
  }

  const totalPages = Math.max(1, Math.ceil(sortedRows.length / PAGE_SIZE));
  const safePage = Math.min(page, totalPages - 1);
  const visible = sortedRows.slice(safePage * PAGE_SIZE, (safePage + 1) * PAGE_SIZE);
  const colCount = Math.max(header.length, ...visible.map((r) => r.length), 1);

  return (
    <div className="preview-table-wrap">
      {truncated && <div className="preview-notice">{t("file.truncated")}</div>}
      <div className="preview-subbar">
        <div className="preview-filter">
          <MagnifyingGlass size={13} className="preview-filter-icon" aria-hidden="true" />
          <input
            type="text"
            className="preview-filter-input"
            value={filter}
            placeholder={t("file.filter_rows")}
            aria-label={t("file.filter_rows")}
            onChange={(event) => {
              setFilter(event.target.value);
              setPage(0);
            }}
          />
          {filter && (
            <button
              type="button"
              className="preview-filter-clear"
              aria-label={t("file.search_close")}
              onClick={() => {
                setFilter("");
                setPage(0);
              }}
            >
              <X size={12} />
            </button>
          )}
        </div>
        <span className="preview-meta-pill">
          {t("file.table_stats", { rows: sortedRows.length, cols: colCount })}
        </span>
      </div>

      <div className="preview-table-scroll">
        <table className="preview-table">
          <thead>
            <tr>
              <th className="preview-table-idx">#</th>
              {Array.from({ length: colCount }, (_, column) => {
                const active = sort?.column === column;
                const label = header[column] ?? "";
                return (
                  <th
                    key={column}
                    aria-sort={
                      active ? (sort.descending ? "descending" : "ascending") : "none"
                    }
                  >
                    <button
                      type="button"
                      onClick={() => {
                        setSort({
                          column,
                          descending: active ? !sort.descending : false,
                        });
                        setPage(0);
                      }}
                    >
                      <span>{label || `Col ${column + 1}`}</span>
                      {active && (
                        <span className="preview-sort-mark" aria-hidden="true">
                          {sort.descending ? "↓" : "↑"}
                        </span>
                      )}
                    </button>
                  </th>
                );
              })}
            </tr>
          </thead>
          <tbody>
            {visible.map((row, rowIndex) => (
              <tr key={safePage * PAGE_SIZE + rowIndex}>
                <td className="preview-table-idx">{safePage * PAGE_SIZE + rowIndex + 1}</td>
                {Array.from({ length: colCount }, (_, col) => (
                  <td key={col}>{row[col] ?? ""}</td>
                ))}
              </tr>
            ))}
          </tbody>
        </table>
      </div>

      {totalPages > 1 && (
        <footer className="viewer-bar panel-image-bar preview-pager">
          <button
            type="button"
            className="top-icon"
            aria-label={t("viewer.prev")}
            title={t("viewer.prev")}
            disabled={safePage === 0}
            onClick={() => setPage(safePage - 1)}
          >
            <CaretLeft size={14} />
          </button>
          <span className="viewer-count">
            {safePage + 1} / {totalPages}
          </span>
          <button
            type="button"
            className="top-icon"
            aria-label={t("viewer.next")}
            title={t("viewer.next")}
            disabled={safePage + 1 >= totalPages}
            onClick={() => setPage(safePage + 1)}
          >
            <CaretRight size={14} />
          </button>
        </footer>
      )}
    </div>
  );
}

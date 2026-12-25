/** Shared right slide-over inspector drawer used by Context & Skills and Plugins. */

import { Check, CircleNotch, Copy, X } from "@phosphor-icons/react";
import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { readSkillDoc, type SkillDoc, type SkillDocTarget } from "../../core/client";
import { t } from "../../i18n";
import { useBackClose } from "../back";
import { MarkdownDoc } from "../MarkdownDoc";
import { useCopy } from "../useCopy";
import { compactPluginPath } from "./pluginPresentation";
import "./inspector.css";

export function InspectorDrawer({
  open,
  title,
  subtitle,
  leading,
  footer,
  onClose,
  children,
}: {
  open: boolean;
  title: ReactNode;
  subtitle?: ReactNode;
  leading?: ReactNode;
  footer?: ReactNode;
  onClose: () => void;
  children: ReactNode;
}) {
  const titleId = useId();
  const sheetRef = useRef<HTMLElement>(null);

  useBackClose(open, onClose);

  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        onClose();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [open, onClose]);

  useEffect(() => {
    if (!open) return;
    sheetRef.current?.focus({ preventScroll: true });
  }, [open]);

  if (!open || typeof document === "undefined") return null;

  return createPortal(
    <div className="insp-layer" role="dialog" aria-modal="true" aria-labelledby={titleId}>
      <div className="insp-scrim" aria-hidden="true" onClick={onClose} />
      <aside ref={sheetRef} className="insp-sheet" tabIndex={-1}>
        <header className="insp-head">
          <div className="insp-head-main">
            {leading}
            <div className="insp-head-text">
              <h2 id={titleId} className="insp-title">
                {title}
              </h2>
              {subtitle !== undefined && subtitle !== null && (
                <div className="insp-subtitle">{subtitle}</div>
              )}
            </div>
          </div>
          <button
            type="button"
            className="insp-close"
            onClick={onClose}
            aria-label={t("common.close")}
            title={t("common.close")}
          >
            <X size={16} aria-hidden="true" />
          </button>
        </header>
        <div className="insp-body">{children}</div>
        {footer !== undefined && footer !== null && <footer className="insp-foot">{footer}</footer>}
      </aside>
    </div>,
    document.body,
  );
}

/** Loads and renders a skill's `SKILL.md` inside `InspectorDrawer`. */
export function SkillDocBody({
  target,
  project,
  fallbackDescription,
  fallbackPath,
}: {
  target: SkillDocTarget;
  project?: string | null;
  fallbackDescription?: string;
  fallbackPath?: string;
}) {
  const [doc, setDoc] = useState<SkillDoc | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const { copied, copy } = useCopy();

  const targetKey = JSON.stringify(target);

  useEffect(() => {
    let alive = true;
    setLoading(true);
    setError(null);
    setDoc(null);
    readSkillDoc(target, project)
      .then((next) => {
        if (alive) setDoc(next);
      })
      .catch((e: unknown) => {
        if (alive) setError(String(e));
      })
      .finally(() => {
        if (alive) setLoading(false);
      });
    return () => {
      alive = false;
    };
  }, [targetKey, project]);

  const path = doc?.path ?? fallbackPath ?? null;

  return (
    <div className="insp-doc">
      {path && (
        <div className="insp-meta-bar">
          <code title={path}>{compactPluginPath(path)}</code>
          <button
            type="button"
            className="btn btn-small"
            onClick={() => copy(doc ? doc.content : path)}
          >
            {copied ? (
              <Check size={12} weight="bold" aria-hidden="true" />
            ) : (
              <Copy size={12} aria-hidden="true" />
            )}
            {t(copied ? "plug.copied" : "plug.copy")}
          </button>
        </div>
      )}

      {loading && (
        <div className="insp-state" role="status">
          <span className="insp-loading">
            <CircleNotch size={14} className="spin" aria-hidden="true" />
            {t("mkt.loading")}
          </span>
        </div>
      )}

      {!loading && error && (
        <>
          <div className="set-error" role="alert">
            {error}
          </div>
          {fallbackDescription && <p className="insp-desc">{fallbackDescription}</p>}
        </>
      )}

      {!loading && !error && doc && (
        <>
          {doc.truncated && (
            <div className="plugin-warning" role="status">
              {t("plug.skill_doc_truncated")}
            </div>
          )}
          <MarkdownDoc text={doc.content} />
        </>
      )}
    </div>
  );
}

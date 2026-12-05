import { CaretLeft } from "@phosphor-icons/react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  discardPluginPreview,
  installReviewedPlugin,
  marketplaceCatalog,
  previewPlugin,
  type CatalogEntry,
} from "../../core/client";
import type { PluginPreview } from "../../core/bindings/PluginPreview";
import { t } from "../../i18n";
import { useBackClose } from "../back";
import {
  PluginChip,
  PluginContentsView,
  PluginCounts,
  PluginDescription,
  PluginOriginal,
} from "./PluginParts";
import { SearchInput, SettingsHeader } from "./Primitives";

export function PluginCatalog({
  name,
  onInstalled,
  onClose,
  onRegisterEscape,
}: {
  name: string;
  onInstalled: () => void;
  onClose: () => void;
  onRegisterEscape?: (fn: (() => boolean) | null) => void;
}) {
  const [entries, setEntries] = useState<CatalogEntry[] | null>(null);
  const [query, setQuery] = useState("");
  const [busyId, setBusyId] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [review, setReview] = useState<{ id: string; preview: PluginPreview } | null>(null);
  const mounted = useRef(true);
  const token = useRef<string | null>(null);

  useBackClose(true, onClose);

  useEffect(() => {
    if (!onRegisterEscape) return;
    onRegisterEscape(() => {
      onClose();
      return true;
    });
    return () => onRegisterEscape(null);
  }, [onClose, onRegisterEscape]);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      if (token.current) void discardPluginPreview(token.current).catch(() => undefined);
    };
  }, []);

  const load = useCallback(async () => {
    const list = await marketplaceCatalog(name);
    if (mounted.current) setEntries(list);
  }, [name]);

  useEffect(() => {
    void load().catch((e: unknown) => {
      if (mounted.current) setError(String(e));
    });
  }, [load]);

  const shown = useMemo(() => {
    const q = query.trim().toLowerCase();
    return entries?.filter((e) => `${e.name} ${e.description ?? ""}`.toLowerCase().includes(q));
  }, [entries, query]);

  const inspect = async (id: string) => {
    if (busyId !== null) return;
    setBusyId(id);
    setError(null);
    try {
      if (token.current) await discardPluginPreview(token.current);
      token.current = null;
      setReview(null);
      const preview = await previewPlugin(id);
      if (!mounted.current) {
        await discardPluginPreview(preview.token);
        return;
      }
      token.current = preview.token;
      setReview({ id, preview });
    } catch (e) {
      if (mounted.current) setError(String(e));
    } finally {
      if (mounted.current) setBusyId(null);
    }
  };

  const cancel = async () => {
    if (busyId !== null || !token.current) return;
    const currentId = review?.id ?? "cancel";
    setBusyId(currentId);
    try {
      await discardPluginPreview(token.current);
      if (mounted.current) {
        token.current = null;
        setReview(null);
      }
    } catch (e) {
      if (mounted.current) setError(String(e));
    } finally {
      if (mounted.current) setBusyId(null);
    }
  };

  const install = async () => {
    if (busyId !== null || !token.current) return;
    const installingId = review?.id ?? "install";
    setBusyId(installingId);
    setError(null);
    const installingToken = token.current;
    token.current = null;
    try {
      await installReviewedPlugin(installingToken);
      if (mounted.current) {
        setReview(null);
        await load();
      }
      onInstalled();
    } catch (e) {
      if (mounted.current) {
        setReview(null);
        setError(String(e));
      }
    } finally {
      if (mounted.current) setBusyId(null);
    }
  };

  return (
    <div className="plugins-page">
      <button type="button" className="prov-back" autoFocus onClick={onClose}>
        <CaretLeft size={13} aria-hidden="true" /> {t("mkt.title")}
      </button>

      <SettingsHeader title={t("mkt.catalog", { name })} />

      <div className="plugin-catalog-search">
        <SearchInput
          value={query}
          onChange={setQuery}
          placeholder={t("mkt.search")}
          label={t("mkt.search")}
          clearLabel={t("set.clear_search")}
        />
      </div>

      {error && (
        <div className="set-error" role="alert">
          {error}
        </div>
      )}
      {!entries && !error && (
        <p className="set-empty" role="status">
          {t("mkt.loading")}
        </p>
      )}
      {busyId !== null && (
        <p className="set-notice-info" role="status">
          {t("mkt.loading")}
        </p>
      )}
      {shown?.length === 0 && <p className="set-empty">{t("mkt.empty")}</p>}

      <div className="plugin-list">
        {shown?.map((entry) => {
          const preview = review?.id === entry.id ? review.preview : null;
          const busy = busyId !== null;
          return (
            <article className="plugin-card" key={entry.id}>
              <div className="plugin-card-header">
                <div className="plugin-identity">
                  <h3>{entry.name}</h3>
                  {entry.version && <span className="plugin-version">{entry.version}</span>}
                  {entry.installed !== null && (
                    <PluginChip tone="accent">
                      {t("mkt.installed", { version: entry.installed })}
                    </PluginChip>
                  )}
                </div>
                {entry.installed === null && (
                  <button
                    type="button"
                    className="btn btn-small"
                    disabled={busy || entry.unavailable !== null}
                    onClick={() => void inspect(entry.id)}
                  >
                    {t("mkt.install")}
                  </button>
                )}
              </div>
              <PluginDescription text={entry.description} />
              {entry.unavailable && <PluginOriginal text={entry.unavailable} />}
              {entry.installed === null && (
                <div className="plugin-catalog-footer">
                  {preview && <PluginCounts contents={preview.contents} />}
                  <button
                    type="button"
                    className="set-link"
                    aria-expanded={preview !== null}
                    disabled={busy || entry.unavailable !== null}
                    onClick={() => void (preview ? cancel() : inspect(entry.id))}
                  >
                    <span aria-hidden="true">{preview ? "▾" : "▸"} </span>
                    {t("plug.contents")}
                  </button>
                </div>
              )}
              {preview && (
                <div className="plugin-review">
                  {(preview.contents.hooks.length > 0 ||
                    preview.contents.mcpServers.length > 0) && (
                    <div className="plugin-warning">
                      <strong>{t("plug.launch_warning")}</strong>
                    </div>
                  )}
                  <PluginContentsView contents={preview.contents} />
                  {preview.notes.length > 0 && (
                    <div className="plugin-warning">
                      <p>{t("plug.component_notes")}</p>
                      <PluginOriginal text={preview.notes.join("\n")} />
                    </div>
                  )}
                  <div className="plugin-actions">
                    {entry.installed === null && (
                      <button
                        type="button"
                        className="btn btn-small btn-accent"
                        disabled={busy}
                        onClick={() => void install()}
                      >
                        {t("plug.confirm_install")}
                      </button>
                    )}
                    <button
                      type="button"
                      className="btn btn-small"
                      disabled={busy}
                      onClick={() => void cancel()}
                    >
                      {t("plug.cancel")}
                    </button>
                  </div>
                </div>
              )}
            </article>
          );
        })}
      </div>
    </div>
  );
}

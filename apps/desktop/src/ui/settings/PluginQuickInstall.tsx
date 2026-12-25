/** Omni-input install modal with live source detection and structured dry-run manifest preview. */

import { CircleNotch, Package, Storefront, Warning, X } from "@phosphor-icons/react";
import { Dialog } from "radix-ui";
import { useCallback, useEffect, useRef, useState } from "react";
import {
  confirmMarketplaceInstall,
  confirmPluginInstall,
  confirmSkillsInstall,
  discardPluginPreview,
  inspectInstallSource,
  type InstallInspection,
  type PluginScope,
  type SkillInstallScope,
} from "../../core/client";
import { t, tp } from "../../i18n";
import { useBackClose } from "../back";
import {
  InstallSourceChip,
  PluginAvatar,
  PluginChip,
  PluginContentsView,
  PluginManifestStats,
  PluginOriginal,
  PluginScopePicker,
} from "./PluginParts";
import { detectInstallSourceKind, hasExecutableComponents } from "./pluginPresentation";

export type PendingInspect = { id: number; raw: string };

export function PluginQuickInstall({
  open,
  onOpenChange,
  project,
  pending,
  onPluginInstalled,
  onMarketplaceAdded,
  onSkillsInstalled,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  project: string | null;
  pending: PendingInspect | null;
  onPluginInstalled: (name: string) => void;
  onMarketplaceAdded: (name: string) => void;
  onSkillsInstalled: (count: number) => void;
}) {
  const [input, setInput] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [staged, setStaged] = useState<InstallInspection | null>(null);
  const [pluginScope, setPluginScope] = useState<PluginScope>("user");
  const [addMarketplace, setAddMarketplace] = useState(false);
  const [skillScope, setSkillScope] = useState<SkillInstallScope>("user");
  const [selectedSkills, setSelectedSkills] = useState<string[]>([]);
  const mounted = useRef(true);
  const activeToken = useRef<string | null>(null);
  const inspectSeq = useRef(0);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      if (activeToken.current) {
        void discardPluginPreview(activeToken.current).catch(() => undefined);
      }
    };
  }, []);

  const discardCurrent = useCallback(async () => {
    const token = activeToken.current;
    activeToken.current = null;
    if (token) {
      await discardPluginPreview(token).catch(() => undefined);
    }
  }, []);

  const closeModal = useCallback(() => {
    if (busy) return;
    void discardCurrent();
    setStaged(null);
    setError(null);
    onOpenChange(false);
  }, [busy, discardCurrent, onOpenChange]);

  useBackClose(open, closeModal);

  const inspect = useCallback(
    async (raw: string) => {
      const trimmed = raw.trim();
      if (!trimmed) return;
      const seq = inspectSeq.current + 1;
      inspectSeq.current = seq;
      setBusy(true);
      setError(null);
      setStaged(null);
      try {
        await discardCurrent();
        if (!mounted.current || inspectSeq.current !== seq) return;
        const result = await inspectInstallSource(trimmed, project);
        if (!mounted.current || inspectSeq.current !== seq) {
          await discardPluginPreview(result.token).catch(() => undefined);
          return;
        }
        activeToken.current = result.token;
        setStaged(result);
        if (result.kind === "plugin") {
          setPluginScope(project ? result.defaultScope : "user");
          setAddMarketplace(false);
        } else if (result.kind === "skills") {
          setSkillScope(project ? result.defaultScope : "user");
          setSelectedSkills(result.skills.filter((s) => s.selected).map((s) => s.name));
        }
      } catch (e) {
        if (mounted.current && inspectSeq.current === seq) setError(String(e));
      } finally {
        if (mounted.current && inspectSeq.current === seq) setBusy(false);
      }
    },
    [discardCurrent, project],
  );

  const lastPendingId = useRef<number>(0);
  useEffect(() => {
    if (pending && pending.id !== lastPendingId.current) {
      lastPendingId.current = pending.id;
      setInput(pending.raw);
      void inspect(pending.raw);
    }
  }, [pending, inspect]);

  const cancelPreview = async () => {
    if (busy) return;
    setBusy(true);
    try {
      await discardCurrent();
      if (mounted.current) {
        setStaged(null);
        setError(null);
      }
    } finally {
      if (mounted.current) setBusy(false);
    }
  };

  const confirmPlugin = async () => {
    if (busy || !staged || staged.kind !== "plugin") return;
    setBusy(true);
    setError(null);
    const token = staged.token;
    activeToken.current = null;
    try {
      const summary = await confirmPluginInstall(token, pluginScope, project, addMarketplace);
      if (mounted.current) {
        setStaged(null);
        setInput("");
        onOpenChange(false);
        onPluginInstalled(summary.name);
      }
    } catch (e) {
      if (mounted.current) {
        setStaged(null);
        setError(String(e));
      }
    } finally {
      if (mounted.current) setBusy(false);
    }
  };

  const confirmMarketplace = async () => {
    if (busy || !staged || staged.kind !== "marketplace") return;
    setBusy(true);
    setError(null);
    const token = staged.token;
    activeToken.current = null;
    try {
      const added = await confirmMarketplaceInstall(token);
      if (mounted.current) {
        setStaged(null);
        setInput("");
        onOpenChange(false);
        onMarketplaceAdded(added.name);
      }
    } catch (e) {
      if (mounted.current) {
        setStaged(null);
        setError(String(e));
      }
    } finally {
      if (mounted.current) setBusy(false);
    }
  };

  const confirmSkills = async () => {
    if (busy || !staged || staged.kind !== "skills" || selectedSkills.length === 0) return;
    setBusy(true);
    setError(null);
    const token = staged.token;
    activeToken.current = null;
    try {
      const outcome = await confirmSkillsInstall(token, selectedSkills, skillScope, project);
      if (mounted.current) {
        setStaged(null);
        setInput("");
        onOpenChange(false);
        onSkillsInstalled(outcome.installed.length);
      }
    } catch (e) {
      if (mounted.current) {
        setStaged(null);
        setError(String(e));
      }
    } finally {
      if (mounted.current) setBusy(false);
    }
  };

  const toggleSkill = (name: string) => {
    setSelectedSkills((prev) =>
      prev.includes(name) ? prev.filter((item) => item !== name) : [...prev, name],
    );
  };

  const detectedKind = detectInstallSourceKind(input);

  return (
    <Dialog.Root
      open={open}
      onOpenChange={(next) => {
        if (!next) closeModal();
        else onOpenChange(true);
      }}
    >
      <Dialog.Portal>
        <Dialog.Overlay className="plugin-modal-scrim" />
        <Dialog.Content
          className="plugin-modal"
          onOpenAutoFocus={(e) => {
            e.preventDefault();
            inputRef.current?.focus();
          }}
          onEscapeKeyDown={(e) => {
            e.stopPropagation();
            if (busy) e.preventDefault();
          }}
        >
          <header className="plugin-modal-head">
            <div>
              <Dialog.Title className="plugin-modal-title">{t("plug.install_modal_title")}</Dialog.Title>
              <Dialog.Description className="plugin-modal-desc">
                {t("plug.quick_hint")}
              </Dialog.Description>
            </div>
            <button
              type="button"
              className="insp-close"
              disabled={busy}
              onClick={closeModal}
              aria-label={t("common.close")}
            >
              <X size={16} aria-hidden="true" />
            </button>
          </header>

          <form
            className="plugin-omni-form"
            onSubmit={(e) => {
              e.preventDefault();
              if (!busy) void inspect(input);
            }}
          >
            <div className="plugin-omni-wrap">
              <input
                ref={inputRef}
                id="plugin-quick-input"
                className="plugin-omni-input"
                spellCheck={false}
                placeholder={t("plug.quick_placeholder")}
                value={input}
                disabled={busy}
                aria-label={t("plug.install_modal_title")}
                onChange={(e) => setInput(e.target.value)}
              />
              {detectedKind && <InstallSourceChip kind={detectedKind} />}
            </div>
            <button
              type="submit"
              className="btn btn-small btn-accent plugin-omni-submit"
              disabled={!input.trim() || busy}
            >
              {busy && !staged ? (
                <>
                  <CircleNotch size={13} className="spin" aria-hidden="true" />
                  {t("plug.quick_checking")}
                </>
              ) : (
                t("plug.quick_check")
              )}
            </button>
          </form>

          {error && (
            <div className="set-error plugin-quick-error" role="alert">
              {error}
            </div>
          )}

          {staged?.kind === "plugin" && (
            <div className="plugin-dryrun-card">
              <div className="plugin-dryrun-head">
                <PluginAvatar name={staged.name} />
                <div className="plugin-dryrun-meta">
                  <div className="plugin-identity">
                    <h3>{staged.name}</h3>
                    {staged.version && <span className="plugin-version">{staged.version}</span>}
                  </div>
                  <div className="plugin-meta-line">{staged.source}</div>
                </div>
                <PluginChip tone="neutral">
                  <Package size={11} aria-hidden="true" />
                  {t("plug.kind_plugin")}
                </PluginChip>
              </div>

              {staged.description && <p className="plugin-dryrun-desc">{staged.description}</p>}

              <PluginManifestStats contents={staged.contents} />

              {hasExecutableComponents(staged.contents) && (
                <div className="plugin-warning plugin-warning-inline">
                  <Warning size={14} aria-hidden="true" />
                  <strong>{t("plug.launch_warning")}</strong>
                </div>
              )}

              <details className="plugin-dryrun-details">
                <summary>{t("plug.show_details")}</summary>
                <PluginContentsView contents={staged.contents} />
              </details>

              {staged.notes.length > 0 && (
                <div className="plugin-warning">
                  <p>{t("plug.component_notes")}</p>
                  <PluginOriginal text={staged.notes.join("\n")} />
                </div>
              )}

              <div className="plugin-dryrun-controls">
                <PluginScopePicker
                  value={pluginScope}
                  onChange={setPluginScope}
                  hasProject={project !== null}
                  disabled={busy}
                />
                {staged.marketplaceName && (
                  <label className="plugin-checkbox">
                    <input
                      type="checkbox"
                      checked={addMarketplace}
                      disabled={busy}
                      onChange={(e) => setAddMarketplace(e.target.checked)}
                    />
                    <span>{t("plug.subscribe_marketplace", { name: staged.marketplaceName })}</span>
                  </label>
                )}
              </div>

              <div className="plugin-modal-actions">
                <button
                  type="button"
                  className="btn btn-small"
                  disabled={busy}
                  onClick={() => void cancelPreview()}
                >
                  {t("plug.cancel")}
                </button>
                <button
                  type="button"
                  className="btn btn-small btn-accent"
                  disabled={busy}
                  onClick={() => void confirmPlugin()}
                >
                  {busy ? (
                    <>
                      <CircleNotch size={13} className="spin" aria-hidden="true" />
                      {t("plug.installing")}
                    </>
                  ) : (
                    t("plug.confirm_install")
                  )}
                </button>
              </div>
            </div>
          )}

          {staged?.kind === "marketplace" && (
            <div className="plugin-dryrun-card">
              <div className="plugin-dryrun-head">
                <span className="plugin-avatar" aria-hidden="true">
                  <Storefront size={17} />
                </span>
                <div className="plugin-dryrun-meta">
                  <div className="plugin-identity">
                    <h3>{staged.name}</h3>
                    {staged.alreadyAdded && (
                      <PluginChip tone="accent">{t("plug.marketplace_already")}</PluginChip>
                    )}
                  </div>
                  <div className="plugin-meta-line">
                    {tp("mkt.count", staged.entries.length)} · {staged.source}
                  </div>
                </div>
              </div>

              {staged.entries.length > 0 && (
                <ul className="plugin-staged-list">
                  {staged.entries.slice(0, 10).map((entry) => (
                    <li key={entry.id}>
                      <strong>{entry.name}</strong>
                      {entry.category && <span className="plugin-muted"> · {entry.category}</span>}
                    </li>
                  ))}
                </ul>
              )}

              <div className="plugin-modal-actions">
                <button
                  type="button"
                  className="btn btn-small"
                  disabled={busy}
                  onClick={() => void cancelPreview()}
                >
                  {t("plug.cancel")}
                </button>
                <button
                  type="button"
                  className="btn btn-small btn-accent"
                  disabled={busy}
                  onClick={() => void confirmMarketplace()}
                >
                  {t("mkt.add_marketplace")}
                </button>
              </div>
            </div>
          )}

          {staged?.kind === "skills" && (
            <div className="plugin-dryrun-card">
              <div className="plugin-dryrun-head">
                <PluginAvatar name={staged.source} category="productivity" />
                <div className="plugin-dryrun-meta">
                  <div className="plugin-identity">
                    <h3>{tp("plug.skills_found", staged.skills.length)}</h3>
                  </div>
                  <div className="plugin-meta-line">{staged.source}</div>
                </div>
                {staged.skills.length > 1 && (
                  <div className="plugin-actions">
                    <button
                      type="button"
                      className="set-link"
                      disabled={busy}
                      onClick={() => setSelectedSkills(staged.skills.map((s) => s.name))}
                    >
                      {t("plug.skills_select_all")}
                    </button>
                    <button
                      type="button"
                      className="set-link"
                      disabled={busy}
                      onClick={() => setSelectedSkills([])}
                    >
                      {t("plug.skills_clear")}
                    </button>
                  </div>
                )}
              </div>

              <div className="plugin-staged-skills">
                {staged.skills.map((skill) => {
                  const checked = selectedSkills.includes(skill.name);
                  return (
                    <label className="plugin-skill-pick" key={skill.name}>
                      <input
                        type="checkbox"
                        checked={checked}
                        disabled={busy}
                        onChange={() => toggleSkill(skill.name)}
                      />
                      <div className="plugin-skill-pick-info">
                        <div className="plugin-identity">
                          <code>{skill.name}</code>
                          {skill.alreadyInstalled && (
                            <PluginChip tone="accent">{t("plug.skills_already")}</PluginChip>
                          )}
                        </div>
                        <p>{skill.description}</p>
                      </div>
                    </label>
                  );
                })}
              </div>

              <div className="plugin-dryrun-controls">
                <PluginScopePicker
                  value={skillScope}
                  onChange={setSkillScope}
                  hasProject={project !== null}
                  disabled={busy}
                />
              </div>

              <div className="plugin-modal-actions">
                <button
                  type="button"
                  className="btn btn-small"
                  disabled={busy}
                  onClick={() => void cancelPreview()}
                >
                  {t("plug.cancel")}
                </button>
                <button
                  type="button"
                  className="btn btn-small btn-accent"
                  disabled={busy || selectedSkills.length === 0}
                  onClick={() => void confirmSkills()}
                >
                  {t("plug.skills_install_selected", { count: selectedSkills.length })}
                </button>
              </div>
            </div>
          )}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

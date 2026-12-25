/**
 * Computer Use settings section: switches between Yaca's built-in native driver
 * and the external `cua-driver` MCP server, with mode-specific controls.
 */

import { Check } from "@phosphor-icons/react";
import { useCallback, useEffect, useId, useRef, useState } from "react";

import {
  computerOverlayPreview,
  computerOverlayPreviewActive,
  computerOverlaySupported,
  cuaDriverStatus,
  onComputerOverlayPreview,
  type ComputerUseMode,
  type CuaDriverStatus,
  type GlowBrightness,
  type GlowStyle,
  type OverlayBarDock,
  type Preferences,
} from "../../core/client";
import { t, type Key } from "../../i18n";
import { useCopy } from "../useCopy";
import { Badge, SettingsSection } from "./Primitives";
import { Row, Segments, Select, Switch } from "./Row";

const MODE_OPTIONS: { value: ComputerUseMode; key: Key }[] = [
  { value: "native", key: "tools.cu_mode_native" },
  { value: "cuaDriver", key: "tools.cu_mode_cua" },
];

const BRIGHTNESS_OPTIONS: { value: GlowBrightness; key: Key }[] = [
  { value: "soft", key: "tools.cu_brightness_soft" },
  { value: "medium", key: "tools.cu_brightness_medium" },
  { value: "bright", key: "tools.cu_brightness_bright" },
];

const STYLE_OPTIONS: { value: GlowStyle; key: Key }[] = [
  { value: "aurora", key: "tools.cu_style_aurora" },
  { value: "teal", key: "tools.cu_style_teal" },
];

const DOCK_OPTIONS: { value: OverlayBarDock; key: Key }[] = [
  { value: "top-left", key: "tools.cu_dock_top_left" },
  { value: "top-center", key: "tools.cu_dock_top_center" },
  { value: "top-right", key: "tools.cu_dock_top_right" },
  { value: "bottom-left", key: "tools.cu_dock_bottom_left" },
  { value: "bottom-center", key: "tools.cu_dock_bottom_center" },
  { value: "bottom-right", key: "tools.cu_dock_bottom_right" },
];

export function ComputerUseSection({
  prefs,
  onPatch,
}: {
  prefs: Preferences;
  onPatch: (change: Partial<Preferences>) => void;
}) {
  const [overlaySupported, setOverlaySupported] = useState(false);
  const [previewing, setPreviewing] = useState(false);
  const [cuaStatus, setCuaStatus] = useState<CuaDriverStatus | null>(null);
  const [cuaChecking, setCuaChecking] = useState(false);
  const [cuaPathDraft, setCuaPathDraft] = useState(prefs.cuaDriver.binaryPath ?? "");
  const mounted = useRef(true);
  const cuaReq = useRef(0);
  const cuaPathInputId = useId();
  const { copied, copy } = useCopy();

  useEffect(() => {
    mounted.current = true;
    let live = true;
    void computerOverlaySupported().then(
      (ok) => live && setOverlaySupported(ok),
      () => live && setOverlaySupported(false),
    );
    void computerOverlayPreviewActive().then(
      (active) => live && setPreviewing(active),
      () => undefined,
    );
    const offPreview = onComputerOverlayPreview((active) => {
      if (live) setPreviewing(active);
    });
    return () => {
      live = false;
      mounted.current = false;
      void offPreview.then((stop) => stop());
    };
  }, []);

  useEffect(() => {
    setCuaPathDraft(prefs.cuaDriver.binaryPath ?? "");
  }, [prefs.cuaDriver.binaryPath]);

  const probeCua = useCallback((binaryPath: string | null) => {
    const seq = ++cuaReq.current;
    setCuaChecking(true);
    void cuaDriverStatus(binaryPath)
      .then(
        (next) => {
          if (mounted.current && cuaReq.current === seq) setCuaStatus(next);
        },
        (e: unknown) => {
          if (mounted.current && cuaReq.current === seq) {
            setCuaStatus({
              installed: false,
              binaryPath: null,
              version: null,
              error: String(e),
              installCommand: "",
            });
          }
        },
      )
      .finally(() => {
        if (mounted.current && cuaReq.current === seq) setCuaChecking(false);
      });
  }, []);

  useEffect(() => {
    if (prefs.computerUse && prefs.computerUseMode === "cuaDriver") {
      probeCua(prefs.cuaDriver.binaryPath);
    }
  }, [prefs.computerUse, prefs.computerUseMode, prefs.cuaDriver.binaryPath, probeCua]);

  const stopPreview = () => {
    if (previewing) {
      setPreviewing(false);
      void computerOverlayPreview(false);
    }
  };

  const togglePreview = () => {
    const next = !previewing;
    setPreviewing(next);
    void computerOverlayPreview(next).then(
      (actual) => {
        if (mounted.current) setPreviewing(actual);
      },
      () => {
        if (mounted.current) setPreviewing(false);
      },
    );
  };

  const normalizedDraft = cuaPathDraft.trim();
  const savedPath = prefs.cuaDriver.binaryPath ?? "";
  const pathDirty = normalizedDraft !== savedPath;

  const saveCuaPath = () => {
    const nextPath = normalizedDraft.length > 0 ? normalizedDraft : null;
    onPatch({
      cuaDriver: {
        ...prefs.cuaDriver,
        binaryPath: nextPath,
      },
    });
  };

  const clearCuaPath = () => {
    setCuaPathDraft("");
    if (prefs.cuaDriver.binaryPath !== null) {
      onPatch({
        cuaDriver: {
          ...prefs.cuaDriver,
          binaryPath: null,
        },
      });
    }
  };

  const barControls = overlaySupported && (
    <>
      <Row name={t("tools.cu_bar")} hint={t("tools.cu_bar_hint")}>
        <Switch
          on={prefs.computerUseBar}
          label={t("tools.cu_bar")}
          onChange={(computerUseBar) => onPatch({ computerUseBar })}
        />
      </Row>

      {prefs.computerUseBar && (
        <Row name={t("tools.cu_dock")} hint={t("tools.cu_dock_hint")}>
          <Select<OverlayBarDock>
            label={t("tools.cu_dock")}
            value={prefs.computerUseBarDock}
            options={[
              ...DOCK_OPTIONS.map((opt) => ({ value: opt.value, label: t(opt.key) })),
              ...(prefs.computerUseBarDock === "free"
                ? [{ value: "free" as const, label: t("tools.cu_dock_free") }]
                : []),
            ]}
            onChange={(computerUseBarDock) =>
              onPatch({
                computerUseBarDock,
                ...(computerUseBarDock !== "free"
                  ? { computerUseBarX: null, computerUseBarY: null }
                  : {}),
              })
            }
          />
        </Row>
      )}
    </>
  );

  return (
    <SettingsSection title={t("settings.computer_use")}>
      <div className="set-rows">
        <Row name={t("tools.computer_use")} hint={t("tools.computer_use_hint")}>
          <Switch
            on={prefs.computerUse}
            label={t("tools.computer_use")}
            onChange={(computerUse) => {
              onPatch({ computerUse });
              if (!computerUse) stopPreview();
            }}
          />
        </Row>

        {prefs.computerUse && (
          <Row name={t("tools.cu_mode")} hint={t("tools.cu_mode_hint")}>
            <Segments<ComputerUseMode>
              label={t("tools.cu_mode")}
              value={prefs.computerUseMode}
              options={MODE_OPTIONS.map((opt) => ({
                value: opt.value,
                label: t(opt.key),
              }))}
              onChange={(computerUseMode) => {
                onPatch({ computerUseMode });
                if (computerUseMode !== "native") stopPreview();
              }}
            />
          </Row>
        )}

        {prefs.computerUse && prefs.computerUseMode === "native" && overlaySupported && (
          <>
            <Row name={t("tools.cu_glow")} hint={t("tools.cu_glow_hint")}>
              <Switch
                on={prefs.computerUseGlow}
                label={t("tools.cu_glow")}
                onChange={(computerUseGlow) => onPatch({ computerUseGlow })}
              />
            </Row>

            {prefs.computerUseGlow && (
              <>
                <Row name={t("tools.cu_brightness")} hint={t("tools.cu_brightness_hint")}>
                  <Segments<GlowBrightness>
                    label={t("tools.cu_brightness")}
                    value={prefs.computerUseGlowBrightness}
                    options={BRIGHTNESS_OPTIONS.map((opt) => ({
                      value: opt.value,
                      label: t(opt.key),
                    }))}
                    onChange={(computerUseGlowBrightness) =>
                      onPatch({ computerUseGlowBrightness })
                    }
                  />
                </Row>

                <Row name={t("tools.cu_style")} hint={t("tools.cu_style_hint")}>
                  <Segments<GlowStyle>
                    label={t("tools.cu_style")}
                    value={prefs.computerUseGlowStyle}
                    options={STYLE_OPTIONS.map((opt) => ({
                      value: opt.value,
                      label: t(opt.key),
                    }))}
                    onChange={(computerUseGlowStyle) => onPatch({ computerUseGlowStyle })}
                  />
                </Row>
              </>
            )}

            {barControls}

            <Row name={t("tools.cu_ripple")} hint={t("tools.cu_ripple_hint")}>
              <Switch
                on={prefs.computerUseClickRipple}
                label={t("tools.cu_ripple")}
                onChange={(computerUseClickRipple) => onPatch({ computerUseClickRipple })}
              />
            </Row>

            <Row name={t("tools.cu_recordings")} hint={t("tools.cu_recordings_hint")}>
              <Switch
                on={prefs.computerUseShowInRecordings}
                label={t("tools.cu_recordings")}
                onChange={(computerUseShowInRecordings) =>
                  onPatch({ computerUseShowInRecordings })
                }
              />
            </Row>

            <Row name={t("tools.cu_preview")} hint={t("tools.cu_preview_hint")}>
              <button type="button" className="btn btn-small" onClick={togglePreview}>
                {t(previewing ? "tools.cu_preview_stop" : "tools.cu_preview_start")}
              </button>
            </Row>
          </>
        )}

        {prefs.computerUse && prefs.computerUseMode === "cuaDriver" && (
          <>
            <div className="set-row set-row-stack">
              <div className="set-key-head">
                <div className="set-row-text">
                  <span className="set-row-name">{t("tools.cu_cua_status")}</span>
                  <span className="set-row-hint">{t("tools.cu_cua_status_hint")}</span>
                </div>
                <div className="set-cua-actions" role="status">
                  {cuaChecking || cuaStatus === null ? (
                    <Badge tone="neutral">{t("tools.cu_cua_checking")}</Badge>
                  ) : cuaStatus.installed ? (
                    <Badge tone="ok">
                      <Check size={11} weight="bold" aria-hidden="true" />
                      {cuaStatus.version
                        ? t("tools.cu_cua_installed_version", { version: cuaStatus.version })
                        : t("tools.cu_cua_installed")}
                    </Badge>
                  ) : (
                    <Badge tone="warn">{t("tools.cu_cua_missing")}</Badge>
                  )}
                  <button
                    type="button"
                    className="btn btn-small"
                    disabled={cuaChecking}
                    onClick={() => probeCua(prefs.cuaDriver.binaryPath)}
                  >
                    {t("tools.cu_cua_check")}
                  </button>
                </div>
              </div>

              {cuaStatus?.installed && cuaStatus.binaryPath && (
                <div className="set-cua-meta">{cuaStatus.binaryPath}</div>
              )}

              {cuaStatus !== null && !cuaStatus.installed && (
                <>
                  {cuaStatus.error && (
                    <div className="set-cua-meta set-cua-meta-err">{cuaStatus.error}</div>
                  )}
                  {cuaStatus.installCommand && (
                    <div className="set-cua-install">
                      <span className="set-row-hint">{t("tools.cu_cua_install_hint")}</span>
                      <div className="set-cmd-box">
                        <code>{cuaStatus.installCommand}</code>
                        <button
                          type="button"
                          className="btn btn-small"
                          onClick={() => copy(cuaStatus.installCommand)}
                        >
                          {t(copied ? "feed.copied" : "feed.copy")}
                        </button>
                      </div>
                    </div>
                  )}
                </>
              )}
            </div>

            <div className="set-row set-row-stack">
              <div className="set-row-text">
                <label htmlFor={cuaPathInputId} className="set-row-name">
                  {t("tools.cu_cua_path")}
                </label>
                <span className="set-row-hint">{t("tools.cu_cua_path_hint")}</span>
              </div>
              <form
                className="set-key-form"
                onSubmit={(e) => {
                  e.preventDefault();
                  if (pathDirty) saveCuaPath();
                }}
              >
                <input
                  id={cuaPathInputId}
                  className="prov-input prov-input-mono"
                  type="text"
                  autoComplete="off"
                  spellCheck={false}
                  placeholder={t("tools.cu_cua_path_placeholder")}
                  value={cuaPathDraft}
                  onChange={(e) => setCuaPathDraft(e.target.value)}
                />
                <button type="submit" className="btn btn-small" disabled={!pathDirty}>
                  {t("prov.key_save")}
                </button>
                {(prefs.cuaDriver.binaryPath !== null || normalizedDraft.length > 0) && (
                  <button type="button" className="btn btn-small" onClick={clearCuaPath}>
                    {t("rules.reset")}
                  </button>
                )}
              </form>
            </div>

            <Row name={t("tools.cu_cua_overlay")} hint={t("tools.cu_cua_overlay_hint")}>
              <Switch
                on={prefs.cuaDriver.overlay}
                label={t("tools.cu_cua_overlay")}
                onChange={(overlay) =>
                  onPatch({
                    cuaDriver: {
                      ...prefs.cuaDriver,
                      overlay,
                    },
                  })
                }
              />
            </Row>

            <Row name={t("tools.cu_cua_extra_tools")} hint={t("tools.cu_cua_extra_tools_hint")}>
              <Switch
                on={prefs.cuaDriver.extraTools}
                label={t("tools.cu_cua_extra_tools")}
                onChange={(extraTools) =>
                  onPatch({
                    cuaDriver: {
                      ...prefs.cuaDriver,
                      extraTools,
                    },
                  })
                }
              />
            </Row>

            {barControls}
          </>
        )}
      </div>
    </SettingsSection>
  );
}

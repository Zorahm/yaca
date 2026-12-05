import { invoke } from "@tauri-apps/api/core";
import { setComputerOverlayLabels } from "./client";
import { inTauri } from "./demo";
import { t } from "../i18n";

/** Keep the native menu in the same language as the window, including changes. */
export async function syncTrayLabels(): Promise<void> {
  if (!inTauri) return;
  try {
    await invoke("set_tray_labels", { open: t("tray.open"), quit: t("common.close") });
  } catch (error) {
    console.error("could not update tray labels", error);
  }
}

/** Keep the native Computer Use floating bar & quick-settings menu localized. */
export async function syncComputerOverlayLabels(): Promise<void> {
  if (!inTauri) return;
  try {
    await setComputerOverlayLabels({
      workingTitle: t("tools.cu_bar_working"),
      workingDefault: t("tools.cu_bar_working_default"),
      waitingTitle: t("tools.cu_bar_waiting"),
      waitingHint: t("tools.cu_bar_waiting_hint"),
      stoppedTitle: t("tools.cu_bar_stopped"),
      stoppedEsc: t("tools.cu_bar_stopped_esc"),
      stoppedUser: t("tools.cu_bar_stopped_user"),
      previewDetail: t("tools.cu_bar_preview_detail"),
      pressPrefix: t("tools.cu_bar_press_prefix"),
      pressSuffix: t("tools.cu_bar_press_suffix"),
      escKey: "Esc",
      menuTitle: t("settings.computer_use"),
      menuGlow: t("tools.cu_glow"),
      menuBrightness: t("tools.cu_brightness"),
      brightnessSoft: t("tools.cu_brightness_soft"),
      brightnessMedium: t("tools.cu_brightness_medium"),
      brightnessBright: t("tools.cu_brightness_bright"),
      menuStyle: t("tools.cu_style"),
      styleAurora: t("tools.cu_style_aurora"),
      styleTeal: t("tools.cu_style_teal"),
      menuRipple: t("tools.cu_ripple"),
      menuMoveBar: t("tools.cu_dock"),
      menuRecordings: t("tools.cu_recordings"),
      menuAllSettings: t("tools.cu_menu_all_settings"),
      menuFooter: t("tools.cu_menu_footer"),
      dockTopLeft: t("tools.cu_dock_top_left"),
      dockTopCenter: t("tools.cu_dock_top_center"),
      dockTopRight: t("tools.cu_dock_top_right"),
      dockBottomLeft: t("tools.cu_dock_bottom_left"),
      dockBottomCenter: t("tools.cu_dock_bottom_center"),
      dockBottomRight: t("tools.cu_dock_bottom_right"),
      dockFree: t("tools.cu_dock_free"),
      dockReset: t("tools.cu_dock_reset"),
      promptAllow: t("tools.cu_prompt_allow"),
      promptAllowSession: t("tools.cu_prompt_allow_session"),
      promptDeny: t("tools.cu_prompt_deny"),
    });
  } catch (error) {
    console.error("could not update computer overlay labels", error);
  }
}

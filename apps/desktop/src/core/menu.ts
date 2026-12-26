/**
 * The system menu: the bar under the title where "File" usually is.
 *
 * It holds one menu, Help, with two items. Built from the webview through
 * Tauri's menu API rather than in the shell, for two reasons: the labels come
 * from the same dictionaries as the rest of the window and change with the
 * language, and what the items do — open a screen — is the window's business
 * and needs no channel back from Rust.
 *
 * This is the menu of a window that keeps the system's frame — macOS and
 * Linux. On Windows the window draws its own title bar and Help lives there
 * (`./frame`, `ui/TitleBar`). The stand has no system menu to put anything in.
 */

import { inTauri } from "./demo";
import { ownTitleBar } from "./frame";

export type HelpMenu = {
  /** The menu's own name. */
  title: string;
  items: Array<{ id: string; text: string; action: () => void }>;
};

/**
 * Puts the Help menu in place, replacing the one from a previous call.
 *
 * On macOS the Help submenu is updated in place in Rust (`set_macos_help_menu`)
 * rather than rebuilding `Menu.default()` and calling `setAsAppMenu()`: replacing
 * `NSApp.mainMenu` after launch strips AppKit's automatic `Start Dictation…` and
 * `Emoji & Symbols` items from the Edit menu. On Linux there is no default worth
 * keeping, and Help is the whole bar.
 */
export async function setHelpMenu(help: HelpMenu): Promise<void> {
  // A window that draws its own title bar has Help in it (`ui/TitleBar`), and
  // a system menu bar under that would be the second strip the bar replaced.
  if (!inTauri || ownTitleBar) return;

  if (navigator.userAgent.includes("Mac")) {
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke("set_macos_help_menu", {
      title: help.title,
      items: help.items.map(({ id, text }) => ({ id, text })),
    });
    return;
  }

  const { Menu, MenuItem, Submenu } = await import("@tauri-apps/api/menu");
  const items = await Promise.all(
    help.items.map((item) =>
      MenuItem.new({ id: item.id, text: item.text, action: item.action }),
    ),
  );
  const menu = await Menu.new({
    items: [await Submenu.new({ text: help.title, items })],
  });
  await menu.setAsAppMenu();
}

/** The version of the running application, as its manifest states it. */
export async function appVersion(): Promise<string> {
  if (!inTauri) {
    // The stand has no binary; the package it is served from is the nearest
    // thing with a version.
    return (await import("../../package.json")).version;
  }
  return (await import("@tauri-apps/api/app")).getVersion();
}

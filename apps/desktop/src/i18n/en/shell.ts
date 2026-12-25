/**
 * English strings: window chrome, sidebar, top bar, title bar, menus, and home screen.
 */

import type { shell as source } from "../ru/shell";

export const shell = {
  "side.new": "New chat",
  "side.projects": "Projects",
  "side.new_here": "New chat in this project",
  "side.new_no_project": "New chat without a project",
  "side.toggle": "Sidebar",
  "side.update_do": "Update",
  "side.update_more": "Details",
  "side.pin_project": "Pin project",
  "side.unpin_project": "Unpin project",
  "side.forget": "Remove project",
  "side.forget_busy": "Close this project's chats first",
  "side.no_projects": "No projects yet",
  "side.working": "Working",
  "side.waiting": "Waiting for input",
  "side.close_chat": "Close chat",

  "top.menu": "App menu",
  "top.sessions": "Sessions",
  "top.search": "Search session",
  "top.back": "Back",
  "top.forward": "Forward",
  "top.processes": "Processes",
  "top.checkpoints": "Checkpoints",
  "panel.tab_mcp": "MCP",
  "panel.tab_lsp": "LSP",
  "panel.toggle": "Right panel",
  "panel.resize": "Panel width",
  "panel.tab_agents": "Agents",
  "panel.tab_contract": "Contract",
  "panel.tab_verify": "Verify",
  "side.resize": "Sidebar width",
  "top.session_menu": "Session menu",
  "top.untitled": "New session",
  "top.rename_hint": "Double-click to rename",

  "home.greeting": "Where should we start?",
  "home.greeting_named": "Where should we start, {name}?",
  "home.pick_project": "Select project",
  "home.pick_title": "Project",
  "home.not_chosen": "None selected",
  "home.lead":
    "Open or create a project, or start without one. You can change the mode, model, and effort before your first message.",
  "home.no_provider": "No provider configured",
  "home.no_provider_hint": "Add a model provider and API key to start chatting.",

  "title.minimize": "Minimize",
  "title.maximize": "Maximize",
  "title.restore": "Restore",
  "title.close": "Minimize to tray",
  "tray.open": "Open Yaca",
  "menu.help": "Help",
  "menu.check_updates": "Check for updates",
  "menu.about": "About Yaca",

  "common.open_project": "Open project",
  "common.close": "Close",
  "common.seconds": "{n}s",
} satisfies Record<keyof typeof source, string>;

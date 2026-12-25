/**
 * German strings: window chrome, sidebar, top bar, title bar, menus, and home screen.
 */

import type { shell as source } from "../ru/shell";

export const shell = {
  "side.new": "Neuer Chat",
  "side.projects": "Projekte",
  "side.new_here": "Neuer Chat in diesem Projekt",
  "side.new_no_project": "Neuer Chat ohne Projekt",
  "side.toggle": "Seitenleiste",
  "side.update_do": "Aktualisieren",
  "side.update_more": "Details",
  "side.pin_project": "Projekt anheften",
  "side.unpin_project": "Projekt lösen",
  "side.forget": "Projekt entfernen",
  "side.forget_busy": "Schließen Sie zuerst die Chats dieses Projekts",
  "side.no_projects": "Noch keine Projekte",
  "side.working": "Arbeitet",
  "side.waiting": "Wartet auf Eingabe",
  "side.close_chat": "Chat schließen",

  "top.menu": "App-Menü",
  "top.sessions": "Sitzungen",
  "top.search": "Sitzung durchsuchen",
  "top.back": "Zurück",
  "top.forward": "Vorwärts",
  "top.processes": "Prozesse",
  "top.checkpoints": "Checkpoints",
  "panel.tab_mcp": "MCP",
  "panel.tab_lsp": "LSP",
  "panel.toggle": "Rechtes Panel",
  "panel.resize": "Panel-Breite",
  "panel.tab_agents": "Agenten",
  "panel.tab_contract": "Vertrag",
  "panel.tab_verify": "Verify",
  "side.resize": "Breite der Seitenleiste",
  "top.session_menu": "Sitzungsmenü",
  "top.untitled": "Neue Sitzung",
  "top.rename_hint": "Doppelklick zum Umbenennen",

  "home.greeting": "Womit möchten Sie starten?",
  "home.greeting_named": "Womit möchten Sie starten, {name}?",
  "home.pick_project": "Projekt auswählen",
  "home.pick_title": "Projekt",
  "home.not_chosen": "Keins ausgewählt",
  "home.lead":
    "Öffnen oder erstellen Sie ein Projekt oder starten Sie ohne Projekt. Modus, Modell und Denktiefe lassen sich vor der ersten Nachricht ändern.",
  "home.no_provider": "Kein Anbieter konfiguriert",
  "home.no_provider_hint": "Fügen Sie einen Modellanbieter und API-Schlüssel hinzu, um zu chatten.",

  "title.minimize": "Minimieren",
  "title.maximize": "Maximieren",
  "title.restore": "Wiederherstellen",
  "title.close": "In Infobereich minimieren",
  "tray.open": "Yaca öffnen",
  "menu.help": "Hilfe",
  "menu.check_updates": "Nach Updates suchen",
  "menu.about": "Über Yaca",

  "common.open_project": "Projekt öffnen",
  "common.close": "Schließen",
  "common.seconds": "{n} s",
} satisfies Record<keyof typeof source, string>;

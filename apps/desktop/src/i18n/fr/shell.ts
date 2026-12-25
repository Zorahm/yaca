/**
 * French strings: window chrome, sidebar, top bar, title bar, menus, and home screen.
 */

import type { shell as source } from "../ru/shell";

export const shell = {
  "side.new": "Nouveau chat",
  "side.projects": "Projets",
  "side.new_here": "Nouveau chat dans ce projet",
  "side.new_no_project": "Nouveau chat sans projet",
  "side.toggle": "Barre latérale",
  "side.update_do": "Mettre à jour",
  "side.update_more": "Détails",
  "side.pin_project": "Épingler le projet",
  "side.unpin_project": "Désépingler le projet",
  "side.forget": "Retirer le projet",
  "side.forget_busy": "Fermez d’abord les chats de ce projet",
  "side.no_projects": "Aucun projet pour l’instant",
  "side.working": "En cours",
  "side.waiting": "En attente de votre réponse",
  "side.close_chat": "Fermer le chat",

  "top.menu": "Menu de l’application",
  "top.sessions": "Sessions",
  "top.search": "Rechercher dans la session",
  "top.back": "Précédent",
  "top.forward": "Suivant",
  "top.processes": "Processus",
  "top.checkpoints": "Points de contrôle",
  "panel.tab_mcp": "MCP",
  "panel.tab_lsp": "LSP",
  "panel.toggle": "Panneau de droite",
  "panel.resize": "Largeur du panneau",
  "panel.tab_agents": "Agents",
  "panel.tab_contract": "Contrat",
  "panel.tab_verify": "Verify",
  "side.resize": "Largeur de la barre latérale",
  "top.session_menu": "Menu de session",
  "top.untitled": "Nouvelle session",
  "top.rename_hint": "Double-cliquez pour renommer",

  "home.greeting": "Par où commençons-nous\u00A0?",
  "home.greeting_named": "Par où commençons-nous, {name}\u00A0?",
  "home.pick_project": "Sélectionner un projet",
  "home.pick_title": "Projet",
  "home.not_chosen": "Aucun sélectionné",
  "home.lead":
    "Ouvrez ou créez un projet, ou commencez sans projet. Vous pouvez choisir le mode, le modèle et le niveau de réflexion avant votre premier message.",
  "home.no_provider": "Aucun fournisseur configuré",
  "home.no_provider_hint": "Ajoutez un fournisseur de modèles et une clé API pour démarrer.",

  "title.minimize": "Réduire",
  "title.maximize": "Agrandir",
  "title.restore": "Restaurer",
  "title.close": "Réduire dans la zone de notification",
  "tray.open": "Ouvrir Yaca",
  "menu.help": "Aide",
  "menu.check_updates": "Vérifier les mises à jour",
  "menu.about": "À propos de Yaca",

  "common.open_project": "Ouvrir un projet",
  "common.close": "Fermer",
  "common.seconds": "{n}\u00A0s",
} satisfies Record<keyof typeof source, string>;

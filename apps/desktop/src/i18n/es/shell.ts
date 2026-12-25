/**
 * Spanish strings: window chrome, sidebar, top bar, title bar, menus, and home screen.
 */

import type { shell as source } from "../ru/shell";

export const shell = {
  "side.new": "Nuevo chat",
  "side.projects": "Proyectos",
  "side.new_here": "Nuevo chat en este proyecto",
  "side.new_no_project": "Nuevo chat sin proyecto",
  "side.toggle": "Barra lateral",
  "side.update_do": "Actualizar",
  "side.update_more": "Detalles",
  "side.pin_project": "Fijar proyecto",
  "side.unpin_project": "Desfijar proyecto",
  "side.forget": "Quitar proyecto",
  "side.forget_busy": "Cierra primero los chats de este proyecto",
  "side.no_projects": "Aún no hay proyectos",
  "side.working": "Trabajando",
  "side.waiting": "Esperando respuesta",
  "side.close_chat": "Cerrar chat",

  "top.menu": "Menú de la aplicación",
  "top.sessions": "Sesiones",
  "top.search": "Buscar en la sesión",
  "top.back": "Atrás",
  "top.forward": "Adelante",
  "top.processes": "Procesos",
  "top.checkpoints": "Puntos de control",
  "panel.tab_mcp": "MCP",
  "panel.tab_lsp": "LSP",
  "panel.toggle": "Panel derecho",
  "panel.resize": "Ancho del panel",
  "panel.tab_agents": "Agentes",
  "panel.tab_contract": "Contrato",
  "panel.tab_verify": "Verify",
  "side.resize": "Ancho de la barra lateral",
  "top.session_menu": "Menú de sesión",
  "top.untitled": "Nueva sesión",
  "top.rename_hint": "Doble clic para renombrar",

  "home.greeting": "¿Por dónde empezamos?",
  "home.greeting_named": "¿Por dónde empezamos, {name}?",
  "home.pick_project": "Seleccionar proyecto",
  "home.pick_title": "Proyecto",
  "home.not_chosen": "Ninguno seleccionado",
  "home.lead":
    "Abre o crea un proyecto, o empieza sin uno. Puedes cambiar el modo, el modelo y el nivel de razonamiento antes de tu primer mensaje.",
  "home.no_provider": "Ningún proveedor configurado",
  "home.no_provider_hint": "Agrega un proveedor de modelos y una clave API para empezar a chatear.",

  "title.minimize": "Minimizar",
  "title.maximize": "Maximizar",
  "title.restore": "Restaurar",
  "title.close": "Minimizar a la bandeja",
  "tray.open": "Abrir Yaca",
  "menu.help": "Ayuda",
  "menu.check_updates": "Buscar actualizaciones",
  "menu.about": "Acerca de Yaca",

  "common.open_project": "Abrir proyecto",
  "common.close": "Cerrar",
  "common.seconds": "{n} s",
} satisfies Record<keyof typeof source, string>;

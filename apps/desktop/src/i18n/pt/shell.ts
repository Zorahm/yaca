/**
 * Brazilian Portuguese strings: window chrome, sidebar, top bar, title bar, menus, and home screen.
 */

import type { shell as source } from "../ru/shell";

export const shell = {
  "side.new": "Novo chat",
  "side.projects": "Projetos",
  "side.new_here": "Novo chat neste projeto",
  "side.new_no_project": "Novo chat sem projeto",
  "side.toggle": "Barra lateral",
  "side.update_do": "Atualizar",
  "side.update_more": "Detalhes",
  "side.pin_project": "Fixar projeto",
  "side.unpin_project": "Desafixar projeto",
  "side.forget": "Remover projeto",
  "side.forget_busy": "Feche os chats deste projeto primeiro",
  "side.no_projects": "Nenhum projeto ainda",
  "side.working": "Trabalhando",
  "side.waiting": "Aguardando resposta",
  "side.close_chat": "Fechar chat",

  "top.menu": "Menu do aplicativo",
  "top.sessions": "Sessões",
  "top.search": "Pesquisar na sessão",
  "top.back": "Voltar",
  "top.forward": "Avançar",
  "top.processes": "Processos",
  "top.checkpoints": "Checkpoints",
  "panel.tab_mcp": "MCP",
  "panel.tab_lsp": "LSP",
  "panel.toggle": "Painel direito",
  "panel.resize": "Largura do painel",
  "panel.tab_agents": "Agentes",
  "panel.tab_contract": "Contrato",
  "panel.tab_verify": "Verify",
  "side.resize": "Largura da barra lateral",
  "top.session_menu": "Menu da sessão",
  "top.untitled": "Nova sessão",
  "top.rename_hint": "Clique duas vezes para renomear",

  "home.greeting": "Por onde começamos?",
  "home.greeting_named": "Por onde começamos, {name}?",
  "home.pick_project": "Selecionar projeto",
  "home.pick_title": "Projeto",
  "home.not_chosen": "Nenhum selecionado",
  "home.lead":
    "Abra ou crie um projeto, ou comece sem um. Você pode alterar o modo, o modelo e o nível de raciocínio antes da primeira mensagem.",
  "home.no_provider": "Nenhum provedor configurado",
  "home.no_provider_hint": "Adicione um provedor de modelos e uma chave de API para começar a conversar.",

  "title.minimize": "Minimizar",
  "title.maximize": "Maximizar",
  "title.restore": "Restaurar",
  "title.close": "Minimizar para a bandeja",
  "tray.open": "Abrir o Yaca",
  "menu.help": "Ajuda",
  "menu.check_updates": "Verificar atualizações",
  "menu.about": "Sobre o Yaca",

  "common.open_project": "Abrir projeto",
  "common.close": "Fechar",
  "common.seconds": "{n} s",
} satisfies Record<keyof typeof source, string>;

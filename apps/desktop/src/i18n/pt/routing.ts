/**
 * Brazilian Portuguese strings: model router, fallback, and Decision (System One) settings.
 */

import type { routing as source } from "../ru/routing";

export const routing = {
  "routing.title": "Roteador",
  "routing.lede":
    "Direcione cada mensagem automaticamente para o modelo certo usando um classificador rápido e regras personalizadas.",
  "routing.state_absent": "Não configurado",
  "routing.state_ready": "Ativo · exibido no seletor de modelos como “{name}”",
  "routing.state_broken": "Erro: {error}",
  "routing.editor": "Configuração do roteador (JSON)",
  "routing.save": "Salvar",
  "routing.remove": "Remover roteador",
  "routing.saved": "Salvo",
  "routing.next_chat":
    "Vale para novos chats. Chats abertos mantêm a configuração atual de modelos.",
  "routing.default_route": "padrão",
  "routing.chip": "Rota: {route} → {model}",
  "routing.menu_broken": "Erro do roteador: {error}",
  "routing.wizard_title": "Configuração rápida",
  "routing.wizard_lede":
    "Escolha três modelos para gerar uma configuração inicial: pedidos complexos vão para o modelo avançado e o restante vai para o padrão. Nada é salvo até você clicar em Salvar.",
  "routing.wizard_decider": "Modelo classificador",
  "routing.wizard_default": "Modelo padrão",
  "routing.wizard_strong": "Modelo avançado",
  "routing.wizard_build": "Gerar configuração",
  "routing.wizard_none": "Nenhum modelo disponível. Conecte um provedor primeiro.",
  "routing.wizard_pick": "Selecionar modelo",
  "routing.decision_hint":
    "Para melhor velocidade, escolha um modelo do servidor Decision configurado acima.",
  "routing.wizard_overwrite": "Substituir a configuração atual?",
  "routing.decision_only_hint":
    "Apenas modelos Decision estão conectados. Adicione um provedor de chat para os modelos padrão e avançado.",
  "fallback.title": "Fallback de modelos",
  "fallback.lede":
    "Alterna automaticamente para o próximo modelo disponível se o ativo falhar ou atingir o limite de requisições. Vale para novos chats.",
  "fallback.enable": "Alternar automaticamente",
  "fallback.enable_hint": "Tenta modelos alternativos de cima para baixo quando o modelo ativo falha.",
  "fallback.add": "Adicionar modelo",
  "fallback.add_pick": "Selecionar modelo…",
  "fallback.empty": "A lista está vazia. Adicione pelo menos um modelo.",
  "fallback.none_available": "Todos os modelos disponíveis já estão na lista.",
  "fallback.no_models": "Nenhum modelo disponível. Conecte e atualize um provedor primeiro.",
  "fallback.move_up": "Mover para cima",
  "fallback.move_down": "Mover para baixo",
  "fallback.remove": "Remover",
  "fallback.chip": "Fallback → {model}",

  "decision.title": "Modelos Decision (System One)",
  "decision.lede":
    "Modelo rápido de pontuação para revisões de segurança no modo Auto e no Computer Use, na ferramenta Decision e no roteamento de modelos. Compartilhado entre todos os projetos.",
  "decision.status_disabled": "Desativado",
  "decision.status_active": "Ativo · {model}",
  "decision.status_unconfigured": "Não configurado",
  "decision.server_title": "Servidores Decision",
  "decision.server_hint":
    "Servidores locais ou na nuvem compatíveis com o protocolo Decision (/v1/systemone), como Ollama, jev-style, LM Studio, llama.cpp ou vLLM. Você também pode escolher ou marcar um modelo Decision em qualquer provedor de LLM.",
  "decision.model_title": "Modelo ativo",
  "decision.model_hint":
    "Compartilhado entre o app desktop e o yaca-cli.",
  "decision.enabled": "Usar modelo Decision",
  "decision.enabled_hint":
    "Revisa a segurança das ferramentas no modo Auto e no Computer Use e ativa a ferramenta Decision.",
  "decision.active_model": "Modelo Decision",
  "decision.model_auto": "Automático",
  "decision.resolved_disabled": "Desativado para novos chats",
  "decision.resolved_explicit": "Manual: {model} · {provider}",
  "decision.resolved_router": "Da config do roteador: {model} · {provider}",
  "decision.resolved_preset": "Padrão no servidor Decision: {model} · {provider}",
  "decision.resolved_missing": "O modelo “{model}” não foi encontrado no provedor. Selecione outro modelo ou atualize.",
  "decision.resolved_none": "Nenhum modelo disponível. Atualize o servidor Decision acima ou selecione um modelo manualmente.",
  "decision.probe_title": "Testar /v1/systemone",
  "decision.probe_hint":
    "Executa um teste rápido de sim/não para verificar o suporte a System One e medir a latência.",
  "decision.probe_run": "Testar",
  "decision.probe_running": "Testando…",
  "decision.probe_badge_systemone": "System One · {ms} ms",
  "decision.probe_badge_chat": "Somente chat · {ms} ms",
  "decision.probe_badge_failed": "Falhou",
  "decision.probe_ok_detail": "Suporta /v1/systemone (pontuação {score} em {ms} ms).",
  "decision.probe_chat_detail":
    "Sem endpoint /v1/systemone ({ms} ms). As requisições usarão o fallback de chat quando ativado.",
  "decision.params_title": "Parâmetros",
  "decision.params_hint":
    "Ajuste o rigor das revisões de segurança, tempos limite e comportamento de fallback.",
  "decision.review_threshold": "Limiar de aprovação",
  "decision.review_threshold_hint":
    "Confiança mínima (0 a 1) para executar uma ação no modo Auto ou no Computer Use sem perguntar. Quanto maior, mais rigoroso (padrão: 0,60).",
  "decision.review_timeout": "Tempo limite da revisão de segurança",
  "decision.review_timeout_hint":
    "Pergunta diretamente a você se o modelo não responder a tempo (padrão: 15 s).",
  "decision.enable_tool": "Ferramenta Decision do agente",
  "decision.enable_tool_hint":
    "Permite que o agente consulte o modelo Decision para decisões rápidas e classificação.",
  "decision.tool_timeout": "Tempo limite da ferramenta Decision",
  "decision.tool_timeout_hint":
    "Tempo máximo de espera por chamada da ferramenta Decision (padrão: 30 s).",
  "decision.chat_fallback": "Fallback pela API de chat",
  "decision.chat_fallback_hint":
    "Recorre a /v1/chat/completions quando /v1/systemone não está disponível, ou usa o modelo do chat para revisões de segurança quando nenhum modelo Decision está definido.",
  "decision.unit_sec": "s",
} satisfies Record<keyof typeof source, string>;

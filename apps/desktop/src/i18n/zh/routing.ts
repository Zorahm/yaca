/**
 * Simplified Chinese strings: model router, fallback, and Decision (System One) settings.
 */

import type { routing as source } from "../ru/routing";

export const routing = {
  "routing.title": "路由器",
  "routing.lede":
    "使用快速分类器和自定义规则，自动将每条消息路由至合适的模型。",
  "routing.state_absent": "未配置",
  "routing.state_ready": "已启用 · 在模型选择器中显示为“{name}”",
  "routing.state_broken": "错误：{error}",
  "routing.editor": "路由器配置（JSON）",
  "routing.save": "保存",
  "routing.remove": "移除路由器",
  "routing.saved": "已保存",
  "routing.next_chat":
    "对新对话生效，已打开的对话将保持当前模型设置。",
  "routing.default_route": "默认",
  "routing.chip": "路由：{route} → {model}",
  "routing.menu_broken": "路由器错误：{error}",
  "routing.wizard_title": "快速配置",
  "routing.wizard_lede":
    "选择三个模型即可生成基础配置：复杂请求交由强力模型处理，其余交由默认模型。点击“保存”前不会应用任何更改。",
  "routing.wizard_decider": "分类模型",
  "routing.wizard_default": "默认模型",
  "routing.wizard_strong": "强力模型",
  "routing.wizard_build": "生成配置",
  "routing.wizard_none": "暂无可用模型，请先连接提供商。",
  "routing.wizard_pick": "选择模型",
  "routing.decision_hint":
    "为获得最快速度，建议选择上方已配置的 Decision 服务器中的模型。",
  "routing.wizard_overwrite": "替换当前配置？",
  "routing.decision_only_hint":
    "当前仅连接了 Decision 模型，请添加对话模型提供商作为默认和强力模型。",
  "fallback.title": "模型回退",
  "fallback.lede":
    "当当前模型失败或触发速率限制时，自动切换至下一个可用模型。对新对话生效。",
  "fallback.enable": "自动切换",
  "fallback.enable_hint": "当前模型失败时，按从上到下的顺序依次尝试备用模型。",
  "fallback.add": "添加模型",
  "fallback.add_pick": "选择模型…",
  "fallback.empty": "列表为空，请至少添加一个模型。",
  "fallback.none_available": "所有可用模型均已在列表中。",
  "fallback.no_models": "暂无可用模型，请先连接并刷新提供商。",
  "fallback.move_up": "上移",
  "fallback.move_down": "下移",
  "fallback.remove": "移除",
  "fallback.chip": "回退 → {model}",

  "decision.title": "Decision 模型（System One）",
  "decision.lede":
    "用于“自动”模式和 Computer Use 安全审查、Decision 工具以及模型路由的快速评分模型，所有项目共享。",
  "decision.status_disabled": "已禁用",
  "decision.status_active": "已启用 · {model}",
  "decision.status_unconfigured": "未配置",
  "decision.server_title": "Decision 服务器",
  "decision.server_hint":
    "支持 Decision 协议（/v1/systemone）的本地或云端服务器，例如 Ollama、jev-style、LM Studio、llama.cpp 或 vLLM。你也可以在任意模型提供商中选择或标记 Decision 模型。",
  "decision.model_title": "当前模型",
  "decision.model_hint":
    "桌面应用与 yaca-cli 共享此设置。",
  "decision.enabled": "使用 Decision 模型",
  "decision.enabled_hint":
    "在“自动”模式和 Computer Use 中审查工具安全性，并启用 Decision 工具。",
  "decision.active_model": "Decision 模型",
  "decision.model_auto": "自动",
  "decision.resolved_disabled": "对新对话禁用",
  "decision.resolved_explicit": "手动指定：{model} · {provider}",
  "decision.resolved_router": "来自路由器配置：{model} · {provider}",
  "decision.resolved_preset": "Decision 服务器默认：{model} · {provider}",
  "decision.resolved_missing": "提供商中未找到模型“{model}”，请选择其他模型或刷新列表。",
  "decision.resolved_none": "暂无可用模型，请刷新上方的 Decision 服务器或手动选择模型。",
  "decision.probe_title": "测试 /v1/systemone",
  "decision.probe_hint":
    "发送一次快速“是/否”探测，以验证 System One 支持并测量延迟。",
  "decision.probe_run": "测试",
  "decision.probe_running": "正在测试…",
  "decision.probe_badge_systemone": "System One · {ms} ms",
  "decision.probe_badge_chat": "仅支持对话接口 · {ms} ms",
  "decision.probe_badge_failed": "失败",
  "decision.probe_ok_detail": "支持 /v1/systemone（评分 {score}，耗时 {ms} ms）。",
  "decision.probe_chat_detail":
    "无 /v1/systemone 端点（{ms} ms）。若已开启回退，请求将回退至对话接口。",
  "decision.params_title": "参数",
  "decision.params_hint":
    "调整安全审查严格度、超时时间及回退行为。",
  "decision.review_threshold": "自动通过阈值",
  "decision.review_threshold_hint":
    "在“自动”模式或 Computer Use 中无需询问即可执行操作的最低置信度（0 到 1）。数值越高越严格（默认：0.60）。",
  "decision.review_timeout": "安全审查超时",
  "decision.review_timeout_hint":
    "模型未在规定时间内响应时，直接向你询问（默认：15 秒）。",
  "decision.enable_tool": "代理 Decision 工具",
  "decision.enable_tool_hint":
    "允许代理调用 Decision 模型进行快速判断和分类。",
  "decision.tool_timeout": "Decision 工具超时",
  "decision.tool_timeout_hint":
    "每次调用 Decision 工具的最长等待时间（默认：30 秒）。",
  "decision.chat_fallback": "对话 API 回退",
  "decision.chat_fallback_hint":
    "当 /v1/systemone 不可用时回退至 /v1/chat/completions；未设置 Decision 模型时，使用对话模型进行安全审查。",
  "decision.unit_sec": "秒",
} satisfies Record<keyof typeof source, string>;

/**
 * Simplified Chinese strings: window chrome, sidebar, top bar, title bar, menus, and home screen.
 */

import type { shell as source } from "../ru/shell";

export const shell = {
  "side.new": "新建对话",
  "side.projects": "项目",
  "side.new_here": "在此项目中新建对话",
  "side.new_no_project": "无项目新建对话",
  "side.toggle": "侧边栏",
  "side.update_do": "更新",
  "side.update_more": "详情",
  "side.pin_project": "固定项目",
  "side.unpin_project": "取消固定项目",
  "side.forget": "移除项目",
  "side.forget_busy": "请先关闭此项目的对话",
  "side.no_projects": "暂无项目",
  "side.working": "运行中",
  "side.waiting": "等待输入",
  "side.close_chat": "关闭对话",

  "top.menu": "应用菜单",
  "top.sessions": "会话",
  "top.search": "搜索会话",
  "top.back": "后退",
  "top.forward": "前进",
  "top.processes": "进程",
  "top.checkpoints": "检查点",
  "panel.tab_mcp": "MCP",
  "panel.tab_lsp": "LSP",
  "panel.toggle": "右侧面板",
  "panel.resize": "调整面板宽度",
  "panel.tab_agents": "代理",
  "panel.tab_contract": "契约",
  "panel.tab_verify": "验证",
  "side.resize": "调整侧边栏宽度",
  "top.session_menu": "会话菜单",
  "top.untitled": "新会话",
  "top.rename_hint": "双击重命名",

  "home.greeting": "从哪里开始？",
  "home.greeting_named": "{name}，从哪里开始？",
  "home.pick_project": "选择项目",
  "home.pick_title": "项目",
  "home.not_chosen": "未选择",
  "home.lead":
    "打开或创建项目，也可以不关联项目直接开始。发送第一条消息前，可随时切换模式、模型和推理强度。",
  "home.no_provider": "未配置提供商",
  "home.no_provider_hint": "请先添加模型提供商和 API 密钥以开始对话。",

  "title.minimize": "最小化",
  "title.maximize": "最大化",
  "title.restore": "还原",
  "title.close": "最小化到托盘",
  "tray.open": "打开 Yaca",
  "menu.help": "帮助",
  "menu.check_updates": "检查更新",
  "menu.about": "关于 Yaca",

  "common.open_project": "打开项目",
  "common.close": "关闭",
  "common.seconds": "{n} 秒",
} satisfies Record<keyof typeof source, string>;

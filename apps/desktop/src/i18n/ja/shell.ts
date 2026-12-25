/**
 * Japanese strings: window chrome, sidebar, top bar, title bar, menus, and home screen.
 */

import type { shell as source } from "../ru/shell";

export const shell = {
  "side.new": "新しいチャット",
  "side.projects": "プロジェクト",
  "side.new_here": "このプロジェクトで新しいチャット",
  "side.new_no_project": "プロジェクトなしで新しいチャット",
  "side.toggle": "サイドバー",
  "side.update_do": "更新",
  "side.update_more": "詳細",
  "side.pin_project": "プロジェクトをピン留め",
  "side.unpin_project": "ピン留めを解除",
  "side.forget": "プロジェクトを削除",
  "side.forget_busy": "先にこのプロジェクトのチャットを閉じてください",
  "side.no_projects": "プロジェクトはまだありません",
  "side.working": "作業中",
  "side.waiting": "入力待ち",
  "side.close_chat": "チャットを閉じる",

  "top.menu": "アプリメニュー",
  "top.sessions": "セッション",
  "top.search": "セッション内を検索",
  "top.back": "戻る",
  "top.forward": "進む",
  "top.processes": "プロセス",
  "top.checkpoints": "チェックポイント",
  "panel.tab_mcp": "MCP",
  "panel.tab_lsp": "LSP",
  "panel.toggle": "右パネル",
  "panel.resize": "パネルの幅",
  "panel.tab_agents": "エージェント",
  "panel.tab_contract": "コントラクト",
  "panel.tab_verify": "検証",
  "side.resize": "サイドバーの幅",
  "top.session_menu": "セッションメニュー",
  "top.untitled": "新しいセッション",
  "top.rename_hint": "ダブルクリックで名前を変更",

  "home.greeting": "何から始めますか？",
  "home.greeting_named": "{name} さん、何から始めますか？",
  "home.pick_project": "プロジェクトを選択",
  "home.pick_title": "プロジェクト",
  "home.not_chosen": "未選択",
  "home.lead":
    "プロジェクトを開くか新しく作成するか、プロジェクトなしで始められます。最初のメッセージを送る前に、モード、モデル、推論レベルを変更できます。",
  "home.no_provider": "プロバイダーが未設定です",
  "home.no_provider_hint": "チャットを始めるには、モデルプロバイダーと API キーを追加してください。",

  "title.minimize": "最小化",
  "title.maximize": "最大化",
  "title.restore": "元に戻す",
  "title.close": "トレイに最小化",
  "tray.open": "Yaca を開く",
  "menu.help": "ヘルプ",
  "menu.check_updates": "更新を確認",
  "menu.about": "Yaca について",

  "common.open_project": "プロジェクトを開く",
  "common.close": "閉じる",
  "common.seconds": "{n}秒",
} satisfies Record<keyof typeof source, string>;

/**
 * Japanese strings: model router, fallback, and Decision (System One) settings.
 */

import type { routing as source } from "../ru/routing";

export const routing = {
  "routing.title": "ルーター",
  "routing.lede":
    "高速な分類器とカスタムルールを使って、各メッセージを最適なモデルへ自動的にルーティングします。",
  "routing.state_absent": "未設定",
  "routing.state_ready": "有効 · モデルピッカーに「{name}」として表示",
  "routing.state_broken": "エラー: {error}",
  "routing.editor": "ルーター設定 (JSON)",
  "routing.save": "保存",
  "routing.remove": "ルーターを削除",
  "routing.saved": "保存しました",
  "routing.next_chat":
    "新しいチャットから適用されます。開いているチャットでは現在のモデル構成が維持されます。",
  "routing.default_route": "デフォルト",
  "routing.chip": "ルート: {route} → {model}",
  "routing.menu_broken": "ルーターエラー: {error}",
  "routing.wizard_title": "クイックセットアップ",
  "routing.wizard_lede":
    "3 つのモデルを選んで基本設定を生成します。難しいリクエストは上位モデルへ、それ以外はデフォルトモデルへルーティングされます。「保存」をクリックするまで保存されません。",
  "routing.wizard_decider": "分類モデル",
  "routing.wizard_default": "デフォルトモデル",
  "routing.wizard_strong": "上位モデル",
  "routing.wizard_build": "設定を生成",
  "routing.wizard_none": "利用可能なモデルがありません。先にプロバイダーを接続してください。",
  "routing.wizard_pick": "モデルを選択",
  "routing.decision_hint":
    "最高速度を得るには、上で設定した Decision サーバーのモデルを選択してください。",
  "routing.wizard_overwrite": "現在の設定を置き換えますか？",
  "routing.decision_only_hint":
    "接続されているのは Decision モデルのみです。デフォルトモデルと上位モデル用にチャットプロバイダーを追加してください。",
  "fallback.title": "モデルフォールバック",
  "fallback.lede":
    "使用中のモデルがエラーになるかレート制限に達したとき、次に利用可能なモデルへ自動で切り替えます。新しいチャットから適用されます。",
  "fallback.enable": "自動で切り替え",
  "fallback.enable_hint": "使用中のモデルが失敗した場合、予備モデルを上から順に試行します。",
  "fallback.add": "モデルを追加",
  "fallback.add_pick": "モデルを選択…",
  "fallback.empty": "リストが空です。モデルを 1 つ以上追加してください。",
  "fallback.none_available": "利用可能なモデルはすべてリストに追加済みです。",
  "fallback.no_models": "利用可能なモデルがありません。先にプロバイダーを接続して更新してください。",
  "fallback.move_up": "上へ移動",
  "fallback.move_down": "下へ移動",
  "fallback.remove": "削除",
  "fallback.chip": "フォールバック → {model}",

  "decision.title": "Decision モデル (System One)",
  "decision.lede":
    "自動モードおよび Computer Use の安全性レビュー、Decision ツール、モデルルーティングに使用する高速なスコアリングモデルです。すべてのプロジェクトで共有されます。",
  "decision.status_disabled": "無効",
  "decision.status_active": "有効 · {model}",
  "decision.status_unconfigured": "未設定",
  "decision.server_title": "Decision サーバー",
  "decision.server_hint":
    "Ollama、jev-style、LM Studio、llama.cpp、vLLM など、Decision プロトコル (/v1/systemone) に対応するローカルまたはクラウドサーバーです。任意の LLM プロバイダー内で Decision モデルを選択またはマークすることもできます。",
  "decision.model_title": "使用モデル",
  "decision.model_hint":
    "デスクトップアプリと yaca-cli で共有されます。",
  "decision.enabled": "Decision モデルを使用",
  "decision.enabled_hint":
    "自動モードと Computer Use でツールの安全性をレビューし、Decision ツールを有効にします。",
  "decision.active_model": "Decision モデル",
  "decision.model_auto": "自動",
  "decision.resolved_disabled": "新しいチャットでは無効",
  "decision.resolved_explicit": "手動: {model} · {provider}",
  "decision.resolved_router": "ルーター設定から: {model} · {provider}",
  "decision.resolved_preset": "Decision サーバーのデフォルト: {model} · {provider}",
  "decision.resolved_missing": "モデル「{model}」がプロバイダー上に見つかりませんでした。別のモデルを選択するか更新してください。",
  "decision.resolved_none": "利用可能なモデルがありません。上の Decision サーバーを更新するか、モデルを手動で選択してください。",
  "decision.probe_title": "/v1/systemone をテスト",
  "decision.probe_hint":
    "簡単な yes/no プローブを実行して System One 対応とレイテンシを確認します。",
  "decision.probe_run": "テスト",
  "decision.probe_running": "テスト中…",
  "decision.probe_badge_systemone": "System One · {ms} ms",
  "decision.probe_badge_chat": "チャットのみ · {ms} ms",
  "decision.probe_badge_failed": "失敗",
  "decision.probe_ok_detail": "/v1/systemone に対応しています (スコア {score}、{ms} ms)。",
  "decision.probe_chat_detail":
    "/v1/systemone エンドポイントがありません ({ms} ms)。有効な場合、リクエストはチャット補完 API にフォールバックします。",
  "decision.params_title": "パラメーター",
  "decision.params_hint":
    "安全性レビューの厳格さ、タイムアウト、フォールバック動作を調整します。",
  "decision.review_threshold": "承認しきい値",
  "decision.review_threshold_hint":
    "自動モードまたは Computer Use の操作を確認なしで実行するための最小信頼度 (0–1)。値が高いほど厳格になります (デフォルト: 0.60)。",
  "decision.review_timeout": "安全性レビューのタイムアウト",
  "decision.review_timeout_hint":
    "制限時間内にモデルから応答がない場合、直接確認を求めます (デフォルト: 15 秒)。",
  "decision.enable_tool": "エージェントの Decision ツール",
  "decision.enable_tool_hint":
    "エージェントが素早い判断や分類のために Decision モデルへ相談できるようにします。",
  "decision.tool_timeout": "Decision ツールのタイムアウト",
  "decision.tool_timeout_hint":
    "Decision ツール呼び出し 1 回あたりの最大待機時間 (デフォルト: 30 秒)。",
  "decision.chat_fallback": "チャット API フォールバック",
  "decision.chat_fallback_hint":
    "/v1/systemone が利用できない場合は /v1/chat/completions にフォールバックし、Decision モデルが未設定の場合はチャットモデルで安全性レビューを行います。",
  "decision.unit_sec": "秒",
} satisfies Record<keyof typeof source, string>;

/**
 * Korean strings: window chrome, sidebar, top bar, title bar, menus, and home screen.
 */

import type { shell as source } from "../ru/shell";

export const shell = {
  "side.new": "새 채팅",
  "side.projects": "프로젝트",
  "side.new_here": "이 프로젝트에서 새 채팅",
  "side.new_no_project": "프로젝트 없이 새 채팅",
  "side.toggle": "사이드바",
  "side.update_do": "업데이트",
  "side.update_more": "세부 정보",
  "side.pin_project": "프로젝트 고정",
  "side.unpin_project": "프로젝트 고정 해제",
  "side.forget": "프로젝트 제거",
  "side.forget_busy": "먼저 이 프로젝트의 채팅을 닫으세요",
  "side.no_projects": "아직 프로젝트가 없습니다",
  "side.working": "작업 중",
  "side.waiting": "입력 대기 중",
  "side.close_chat": "채팅 닫기",

  "top.menu": "앱 메뉴",
  "top.sessions": "세션",
  "top.search": "세션 검색",
  "top.back": "뒤로",
  "top.forward": "앞으로",
  "top.processes": "프로세스",
  "top.checkpoints": "체크포인트",
  "panel.tab_mcp": "MCP",
  "panel.tab_lsp": "LSP",
  "panel.toggle": "오른쪽 패널",
  "panel.resize": "패널 너비",
  "panel.tab_agents": "에이전트",
  "panel.tab_contract": "계약",
  "panel.tab_verify": "검증",
  "side.resize": "사이드바 너비",
  "top.session_menu": "세션 메뉴",
  "top.untitled": "새 세션",
  "top.rename_hint": "더블클릭하여 이름 변경",

  "home.greeting": "어디서부터 시작할까요?",
  "home.greeting_named": "{name}님, 어디서부터 시작할까요?",
  "home.pick_project": "프로젝트 선택",
  "home.pick_title": "프로젝트",
  "home.not_chosen": "선택 안 됨",
  "home.lead":
    "프로젝트를 열거나 새로 만들고, 프로젝트 없이 시작할 수도 있습니다. 첫 메시지를 보내기 전에 모드, 모델, 추론 수준을 변경할 수 있습니다.",
  "home.no_provider": "구성된 공급자가 없습니다",
  "home.no_provider_hint": "채팅을 시작하려면 모델 공급자와 API 키를 추가하세요.",

  "title.minimize": "최소화",
  "title.maximize": "최대화",
  "title.restore": "이전 크기로 복원",
  "title.close": "트레이로 최소화",
  "tray.open": "Yaca 열기",
  "menu.help": "도움말",
  "menu.check_updates": "업데이트 확인",
  "menu.about": "Yaca 정보",

  "common.open_project": "프로젝트 열기",
  "common.close": "닫기",
  "common.seconds": "{n}초",
} satisfies Record<keyof typeof source, string>;

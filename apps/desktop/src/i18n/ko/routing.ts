/**
 * Korean strings: model router, fallback, and Decision (System One) settings.
 */

import type { routing as source } from "../ru/routing";

export const routing = {
  "routing.title": "라우터",
  "routing.lede":
    "빠른 분류기와 사용자 지정 규칙을 사용해 각 메시지를 알맞은 모델로 자동 라우팅합니다.",
  "routing.state_absent": "미구성",
  "routing.state_ready": "활성 · 모델 선택 목록 표시 이름: “{name}”",
  "routing.state_broken": "오류: {error}",
  "routing.editor": "라우터 설정 (JSON)",
  "routing.save": "저장",
  "routing.remove": "라우터 제거",
  "routing.saved": "저장됨",
  "routing.next_chat":
    "새 채팅부터 적용됩니다. 열려 있는 채팅은 현재 모델 구성을 유지합니다.",
  "routing.default_route": "기본",
  "routing.chip": "경로: {route} → {model}",
  "routing.menu_broken": "라우터 오류: {error}",
  "routing.wizard_title": "빠른 설정",
  "routing.wizard_lede":
    "세 가지 모델을 선택해 기본 구성을 생성합니다. 복잡한 요청은 고성능 모델로, 나머지 요청은 기본 모델로 전달됩니다. 저장을 누르기 전까지는 적용되지 않습니다.",
  "routing.wizard_decider": "분류기 모델",
  "routing.wizard_default": "기본 모델",
  "routing.wizard_strong": "고성능 모델",
  "routing.wizard_build": "구성 생성",
  "routing.wizard_none": "사용 가능한 모델이 없습니다. 먼저 공급자를 연결하세요.",
  "routing.wizard_pick": "모델 선택",
  "routing.decision_hint":
    "최고의 속도를 얻으려면 위에 구성된 Decision 서버의 모델을 선택하세요.",
  "routing.wizard_overwrite": "현재 구성을 덮어쓸까요?",
  "routing.decision_only_hint":
    "Decision 모델만 연결되어 있습니다. 기본 모델과 고성능 모델로 사용할 채팅 공급자를 추가하세요.",
  "fallback.title": "모델 폴백",
  "fallback.lede":
    "현재 모델이 실패하거나 요청 한도에 도달하면 다음 사용 가능한 모델로 자동 전환합니다. 새 채팅부터 적용됩니다.",
  "fallback.enable": "자동 전환",
  "fallback.enable_hint": "현재 모델이 실패하면 대체 모델을 위에서 아래 순서대로 시도합니다.",
  "fallback.add": "모델 추가",
  "fallback.add_pick": "모델 선택…",
  "fallback.empty": "목록이 비어 있습니다. 모델을 하나 이상 추가하세요.",
  "fallback.none_available": "사용 가능한 모든 모델이 이미 목록에 있습니다.",
  "fallback.no_models": "사용 가능한 모델이 없습니다. 먼저 공급자를 연결하고 새로고침하세요.",
  "fallback.move_up": "위로 이동",
  "fallback.move_down": "아래로 이동",
  "fallback.remove": "제거",
  "fallback.chip": "폴백 → {model}",

  "decision.title": "Decision 모델 (System One)",
  "decision.lede":
    "자동 모드와 Computer Use의 안전 검토, Decision 도구, 모델 라우팅에 사용하는 빠른 평가 모델입니다. 모든 프로젝트에서 공유됩니다.",
  "decision.status_disabled": "비활성화됨",
  "decision.status_active": "활성 · {model}",
  "decision.status_unconfigured": "미구성",
  "decision.server_title": "Decision 서버",
  "decision.server_hint":
    "Ollama, jev-style, LM Studio, llama.cpp, vLLM 등 Decision 프로토콜(/v1/systemone)을 지원하는 로컬 또는 클라우드 서버입니다. 일반 LLM 공급자에서도 Decision 모델을 선택하거나 지정할 수 있습니다.",
  "decision.model_title": "활성 모델",
  "decision.model_hint":
    "데스크톱 앱과 yaca-cli에서 공유됩니다.",
  "decision.enabled": "Decision 모델 사용",
  "decision.enabled_hint":
    "자동 모드와 Computer Use에서 도구 안전성을 검토하고 Decision 도구를 활성화합니다.",
  "decision.active_model": "Decision 모델",
  "decision.model_auto": "자동",
  "decision.resolved_disabled": "새 채팅에서 비활성화됨",
  "decision.resolved_explicit": "수동: {model} · {provider}",
  "decision.resolved_router": "라우터 설정에서 가져옴: {model} · {provider}",
  "decision.resolved_preset": "Decision 서버 기본값: {model} · {provider}",
  "decision.resolved_missing": "공급자에서 “{model}” 모델을 찾을 수 없습니다. 다른 모델을 선택하거나 새로고침하세요.",
  "decision.resolved_none": "사용 가능한 모델이 없습니다. 위의 Decision 서버를 새로고침하거나 모델을 직접 선택하세요.",
  "decision.probe_title": "/v1/systemone 테스트",
  "decision.probe_hint":
    "간단한 예/아니오 테스트를 실행해 System One 지원 여부와 지연 시간을 측정합니다.",
  "decision.probe_run": "테스트",
  "decision.probe_running": "테스트 중…",
  "decision.probe_badge_systemone": "System One · {ms} ms",
  "decision.probe_badge_chat": "채팅 전용 · {ms} ms",
  "decision.probe_badge_failed": "실패",
  "decision.probe_ok_detail": "/v1/systemone 지원 (점수 {score}, {ms} ms).",
  "decision.probe_chat_detail":
    "/v1/systemone 엔드포인트 없음 ({ms} ms). 활성화 시 채팅 완료 API로 대체 요청합니다.",
  "decision.params_title": "매개변수",
  "decision.params_hint":
    "안전 검토 엄격도, 제한 시간 및 대체 동작을 조정합니다.",
  "decision.review_threshold": "승인 임계값",
  "decision.review_threshold_hint":
    "자동 모드나 Computer Use에서 확인 없이 작업을 실행하기 위한 최소 신뢰도(0–1)입니다. 높을수록 엄격합니다(기본값: 0.60).",
  "decision.review_timeout": "안전 검토 제한 시간",
  "decision.review_timeout_hint":
    "제한 시간 내에 모델이 응답하지 않으면 직접 확인을 요청합니다(기본값: 15초).",
  "decision.enable_tool": "에이전트 Decision 도구",
  "decision.enable_tool_hint":
    "에이전트가 빠른 판단과 분류를 위해 Decision 모델을 호출할 수 있게 합니다.",
  "decision.tool_timeout": "Decision 도구 제한 시간",
  "decision.tool_timeout_hint":
    "Decision 도구 호출당 최대 대기 시간입니다(기본값: 30초).",
  "decision.chat_fallback": "채팅 API 폴백",
  "decision.chat_fallback_hint":
    "/v1/systemone을 사용할 수 없을 때 /v1/chat/completions로 대체하거나, Decision 모델이 설정되지 않았을 때 채팅 모델로 안전 검토를 수행합니다.",
  "decision.unit_sec": "초",
} satisfies Record<keyof typeof source, string>;

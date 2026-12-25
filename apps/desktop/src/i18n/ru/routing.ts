/**
 * Russian strings: the model router — the settings section, the feed note and the
 * switcher's notice. The source of these keys: `../en/routing.ts` has to cover them.
 */

export const routing = {
  "routing.title": "Маршрутизатор",
  "routing.lede":
    "Автоматически направляет каждое сообщение нужной модели с помощью быстрого классификатора и ваших правил.",
  "routing.state_absent": "Не настроен",
  "routing.state_ready": "Активен · в списке моделей как «{name}»",
  "routing.state_broken": "Ошибка: {error}",
  "routing.editor": "Конфигурация маршрутизатора (JSON)",
  "routing.save": "Сохранить",
  "routing.remove": "Удалить маршрутизатор",
  "routing.saved": "Сохранено",
  "routing.next_chat":
    "Действует в новых чатах. Открытые чаты сохраняют текущую настройку моделей.",
  "routing.default_route": "по умолчанию",
  "routing.chip": "Маршрут: {route} → {model}",
  "routing.menu_broken": "Ошибка маршрутизатора: {error}",
  "routing.wizard_title": "Быстрая настройка",
  "routing.wizard_lede":
    "Выберите три модели для базового конфига: сложные запросы пойдут на сильную модель, остальные — на модель по умолчанию. Ничего не сохранится, пока вы не нажмёте «Сохранить».",
  "routing.wizard_decider": "Модель-классификатор",
  "routing.wizard_default": "Модель по умолчанию",
  "routing.wizard_strong": "Сильная модель",
  "routing.wizard_build": "Сгенерировать конфиг",
  "routing.wizard_none": "Нет доступных моделей. Сначала подключите провайдера.",
  "routing.wizard_pick": "Выберите модель",
  "routing.decision_hint":
    "Для максимальной скорости выберите модель с сервера Decision выше.",
  "routing.wizard_overwrite": "Заменить текущий конфиг?",
  "routing.decision_only_hint":
    "Подключены только Decision-модели. Добавьте чат-провайдера для основной и сильной модели.",
  "fallback.title": "Автозамена моделей",
  "fallback.lede":
    "Автоматически переключается на следующую доступную модель при сбое или лимите текущей. Действует в новых чатах.",
  "fallback.enable": "Переключаться автоматически",
  "fallback.enable_hint": "Пробовать резервные модели сверху вниз при сбое активной модели.",
  "fallback.add": "Добавить модель",
  "fallback.add_pick": "Выберите модель…",
  "fallback.empty": "Список пуст. Добавьте хотя бы одну модель.",
  "fallback.none_available": "Все доступные модели уже в списке.",
  "fallback.no_models": "Нет доступных моделей. Сначала подключите и обновите провайдера.",
  "fallback.move_up": "Выше",
  "fallback.move_down": "Ниже",
  "fallback.remove": "Убрать",
  "fallback.chip": "Автозамена → {model}",

  "decision.title": "Decision-модели (System One)",
  "decision.lede":
    "Быстрая оценочная модель для проверки безопасности в режиме Авто и Computer Use, инструмента Decision и маршрутизации моделей. Общая для всех проектов.",
  "decision.status_disabled": "Выключено",
  "decision.status_active": "Активна · {model}",
  "decision.status_unconfigured": "Не настроена",
  "decision.server_title": "Серверы Decision",
  "decision.server_hint":
    "Локальные или облачные серверы с протоколом Decision (/v1/systemone), например Ollama, jev-style, LM Studio, llama.cpp или vLLM. Decision-модель также можно выбрать или отметить внутри любого LLM-провайдера.",
  "decision.model_title": "Активная модель",
  "decision.model_hint":
    "Общая для десктопного приложения и yaca-cli.",
  "decision.enabled": "Использовать Decision-модель",
  "decision.enabled_hint":
    "Проверяет безопасность инструментов в режиме Авто и Computer Use и включает инструмент Decision.",
  "decision.active_model": "Decision-модель",
  "decision.model_auto": "Автоматически",
  "decision.resolved_disabled": "Выключена для новых чатов",
  "decision.resolved_explicit": "Вручную: {model} · {provider}",
  "decision.resolved_router": "Из конфига маршрутизатора: {model} · {provider}",
  "decision.resolved_preset": "По умолчанию на сервере Decision: {model} · {provider}",
  "decision.resolved_missing": "Модель «{model}» не найдена у провайдера. Выберите другую или обновите список.",
  "decision.resolved_none": "Нет доступной модели. Обновите сервер Decision выше или выберите модель вручную.",
  "decision.probe_title": "Проверить /v1/systemone",
  "decision.probe_hint":
    "Отправляет быстрый тестовый запрос да/нет, чтобы проверить поддержку System One и измерить задержку.",
  "decision.probe_run": "Проверить",
  "decision.probe_running": "Проверка…",
  "decision.probe_badge_systemone": "System One · {ms} мс",
  "decision.probe_badge_chat": "Только чат · {ms} мс",
  "decision.probe_badge_failed": "Ошибка",
  "decision.probe_ok_detail": "Поддерживает /v1/systemone (оценка {score} за {ms} мс).",
  "decision.probe_chat_detail":
    "Маршрут /v1/systemone недоступен ({ms} мс). При включённом резерве запросы пойдут через чат-API.",
  "decision.params_title": "Параметры",
  "decision.params_hint":
    "Настройка строгости проверки безопасности, таймаутов и резервного поведения.",
  "decision.review_threshold": "Порог одобрения",
  "decision.review_threshold_hint":
    "Минимальная уверенность (от 0 до 1) для запуска действия в Авто или Computer Use без подтверждения. Выше — строже (по умолчанию: 0.60).",
  "decision.review_timeout": "Таймаут проверки безопасности",
  "decision.review_timeout_hint":
    "Спросит разрешение у вас, если модель не успеет ответить (по умолчанию: 15 с).",
  "decision.enable_tool": "Инструмент Decision для агента",
  "decision.enable_tool_hint":
    "Позволяет агенту обращаться к Decision-модели за быстрыми оценками и классификацией.",
  "decision.tool_timeout": "Таймаут инструмента Decision",
  "decision.tool_timeout_hint":
    "Максимальное время ожидания одного вызова инструмента Decision (по умолчанию: 30 с).",
  "decision.chat_fallback": "Резервный чат-API",
  "decision.chat_fallback_hint":
    "Переключаться на /v1/chat/completions, если /v1/systemone недоступен, или использовать модель чата для проверки безопасности, когда Decision-модель не выбрана.",
  "decision.unit_sec": "с",
} as const;

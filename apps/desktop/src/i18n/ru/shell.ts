/**
 * Russian strings: the frame of the window — sidebar, top bar, title bar,
 * menus, home screen. The source of these keys: `../en/shell.ts` has to cover
 * them.
 */

export const shell = {
  // --- sidebar ---------------------------------------------------------
  "side.new": "Новый чат",
  "side.projects": "Проекты",
  "side.new_here": "Новый чат в этом проекте",
  "side.new_no_project": "Новый чат без проекта",
  "side.toggle": "Боковая панель",
  "side.update_do": "Обновить",
  "side.update_more": "Подробнее",
  "side.pin_project": "Закрепить проект",
  "side.unpin_project": "Открепить проект",
  "side.forget": "Убрать проект",
  "side.forget_busy": "Сначала закройте чаты этого проекта",
  "side.no_projects": "Проектов пока нет",
  "side.working": "Работает",
  "side.waiting": "Ждёт ответа",
  "side.close_chat": "Закрыть чат",

  // --- top bar ---------------------------------------------------------
  "top.menu": "Меню приложения",
  "top.sessions": "Сессии",
  "top.search": "Поиск по сессии",
  "top.back": "Назад",
  "top.forward": "Вперёд",
  "top.processes": "Процессы",
  "top.checkpoints": "Чекпоинты",
  "panel.tab_mcp": "MCP",
  "panel.tab_lsp": "LSP",
  "panel.toggle": "Правая панель",
  "panel.resize": "Ширина панели",
  "panel.tab_agents": "Агенты",
  "panel.tab_contract": "Контракт",
  "panel.tab_verify": "Проверка",
  "side.resize": "Ширина боковой панели",
  "top.session_menu": "Меню сессии",
  "top.untitled": "Новая сессия",
  "top.rename_hint": "Двойной клик для переименования",

  // --- home screen -----------------------------------------------------
  "home.greeting": "С чего начнём?",
  "home.greeting_named": "С чего начнём, {name}?",
  "home.pick_project": "Выбрать проект",
  "home.pick_title": "Проект",
  "home.not_chosen": "Не выбран",
  "home.lead":
    "Откройте или создайте проект либо начните без него. Режим, модель и уровень рассуждений можно сменить до первого сообщения.",
  "home.no_provider": "Провайдер не настроен",
  "home.no_provider_hint": "Добавьте провайдера моделей и API-ключ, чтобы начать работу.",

  "title.minimize": "Свернуть",
  "title.maximize": "Развернуть",
  "title.restore": "Восстановить",
  "title.close": "Свернуть в трей",
  "tray.open": "Открыть Yaca",
  "menu.help": "Справка",
  "menu.check_updates": "Проверить обновления",
  "menu.about": "О Yaca",

  // --- common ----------------------------------------------------------
  "common.open_project": "Открыть проект",
  "common.close": "Закрыть",
  "common.seconds": "{n} с",
} as const;

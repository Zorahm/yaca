/**
 * German strings: model router, fallback, and Decision (System One) settings.
 */

import type { routing as source } from "../ru/routing";

export const routing = {
  "routing.title": "Router",
  "routing.lede":
    "Leitet jede Nachricht über ein schnelles Klassifizierungsmodell und eigene Regeln automatisch an das passende Modell weiter.",
  "routing.state_absent": "Nicht konfiguriert",
  "routing.state_ready": "Aktiv · in der Modellauswahl als „{name}“ aufgeführt",
  "routing.state_broken": "Fehler: {error}",
  "routing.editor": "Router-Konfiguration (JSON)",
  "routing.save": "Speichern",
  "routing.remove": "Router entfernen",
  "routing.saved": "Gespeichert",
  "routing.next_chat":
    "Gilt für neue Chats. Geöffnete Chats behalten ihre aktuelle Modellkonfiguration.",
  "routing.default_route": "Standard",
  "routing.chip": "Route: {route} → {model}",
  "routing.menu_broken": "Router-Fehler: {error}",
  "routing.wizard_title": "Schnelleinrichtung",
  "routing.wizard_lede":
    "Wählen Sie drei Modelle aus, um eine Startkonfiguration zu erzeugen: komplexe Anfragen gehen an das starke Modell, alle anderen an das Standardmodell. Gespeichert wird erst, wenn Sie auf „Speichern“ klicken.",
  "routing.wizard_decider": "Klassifizierungsmodell",
  "routing.wizard_default": "Standardmodell",
  "routing.wizard_strong": "Starkes Modell",
  "routing.wizard_build": "Konfiguration erzeugen",
  "routing.wizard_none": "Keine Modelle verfügbar. Verbinden Sie zuerst einen Anbieter.",
  "routing.wizard_pick": "Modell auswählen",
  "routing.decision_hint":
    "Für maximale Geschwindigkeit wählen Sie ein Modell vom oben konfigurierten Decision-Server.",
  "routing.wizard_overwrite": "Aktuelle Konfiguration ersetzen?",
  "routing.decision_only_hint":
    "Es sind nur Decision-Modelle verbunden. Fügen Sie einen Chat-Anbieter für das Standardmodell und das starke Modell hinzu.",
  "fallback.title": "Modell-Fallback",
  "fallback.lede":
    "Wechselt automatisch zum nächsten verfügbaren Modell, wenn das aktive Modell fehlschlägt oder ein Rate-Limit erreicht. Gilt für neue Chats.",
  "fallback.enable": "Automatisch wechseln",
  "fallback.enable_hint": "Probiert Ausweichmodelle von oben nach unten durch, wenn das aktive Modell ausfällt.",
  "fallback.add": "Modell hinzufügen",
  "fallback.add_pick": "Modell auswählen…",
  "fallback.empty": "Die Liste ist leer. Fügen Sie mindestens ein Modell hinzu.",
  "fallback.none_available": "Alle verfügbaren Modelle sind bereits in der Liste.",
  "fallback.no_models": "Keine Modelle verfügbar. Verbinden und aktualisieren Sie zuerst einen Anbieter.",
  "fallback.move_up": "Nach oben",
  "fallback.move_down": "Nach unten",
  "fallback.remove": "Entfernen",
  "fallback.chip": "Fallback → {model}",

  "decision.title": "Decision-Modelle (System One)",
  "decision.lede":
    "Schnelles Bewertungsmodell für Sicherheitsprüfungen in Auto und Computer Use, für das Decision-Tool und für das Modell-Routing. Gilt für alle Projekte.",
  "decision.status_disabled": "Deaktiviert",
  "decision.status_active": "Aktiv · {model}",
  "decision.status_unconfigured": "Nicht konfiguriert",
  "decision.server_title": "Decision-Server",
  "decision.server_hint":
    "Lokale oder Cloud-Server mit dem Decision-Protokoll (/v1/systemone), z. B. Ollama, jev-style, LM Studio, llama.cpp oder vLLM. Sie können auch in jedem LLM-Anbieter ein Decision-Modell auswählen oder markieren.",
  "decision.model_title": "Aktives Modell",
  "decision.model_hint":
    "Wird von der Desktop-App und yaca-cli gemeinsam genutzt.",
  "decision.enabled": "Decision-Modell verwenden",
  "decision.enabled_hint":
    "Prüft die Tool-Sicherheit in Auto und Computer Use und aktiviert das Decision-Tool.",
  "decision.active_model": "Decision-Modell",
  "decision.model_auto": "Automatisch",
  "decision.resolved_disabled": "Für neue Chats deaktiviert",
  "decision.resolved_explicit": "Manuell: {model} · {provider}",
  "decision.resolved_router": "Aus Router-Konfiguration: {model} · {provider}",
  "decision.resolved_preset": "Standard auf Decision-Server: {model} · {provider}",
  "decision.resolved_missing": "Modell „{model}“ wurde beim Anbieter nicht gefunden. Wählen Sie ein anderes Modell oder aktualisieren Sie die Liste.",
  "decision.resolved_none": "Kein Modell verfügbar. Aktualisieren Sie den Decision-Server oben oder wählen Sie manuell ein Modell aus.",
  "decision.probe_title": "/v1/systemone testen",
  "decision.probe_hint":
    "Führt eine kurze Ja/Nein-Prüfung durch, um die Unterstützung für System One zu verifizieren und die Latenz zu messen.",
  "decision.probe_run": "Testen",
  "decision.probe_running": "Wird getestet…",
  "decision.probe_badge_systemone": "System One · {ms} ms",
  "decision.probe_badge_chat": "Nur Chat · {ms} ms",
  "decision.probe_badge_failed": "Fehlgeschlagen",
  "decision.probe_ok_detail": "Unterstützt /v1/systemone (Score {score} in {ms} ms).",
  "decision.probe_chat_detail":
    "Kein /v1/systemone-Endpunkt ({ms} ms). Wenn aktiviert, weichen Anfragen auf Chat Completions aus.",
  "decision.params_title": "Parameter",
  "decision.params_hint":
    "Strenge der Sicherheitsprüfung, Timeouts und Fallback-Verhalten anpassen.",
  "decision.review_threshold": "Freigabeschwelle",
  "decision.review_threshold_hint":
    "Mindestkonfidenz (0 bis 1), um eine Aktion in Auto oder Computer Use ohne Rückfrage auszuführen. Höhere Werte sind strenger (Standard: 0,60).",
  "decision.review_timeout": "Timeout für Sicherheitsprüfung",
  "decision.review_timeout_hint":
    "Fragt Sie direkt, wenn das Modell nicht rechtzeitig antwortet (Standard: 15 s).",
  "decision.enable_tool": "Decision-Tool für Agenten",
  "decision.enable_tool_hint":
    "Erlaubt dem Agenten, das Decision-Modell für schnelle Einschätzungen und Klassifizierungen hinzuzuziehen.",
  "decision.tool_timeout": "Timeout für Decision-Tool",
  "decision.tool_timeout_hint":
    "Maximale Wartezeit pro Aufruf des Decision-Tools (Standard: 30 s).",
  "decision.chat_fallback": "Chat-API-Fallback",
  "decision.chat_fallback_hint":
    "Weicht auf /v1/chat/completions aus, wenn /v1/systemone nicht verfügbar ist, oder nutzt das Chat-Modell für Sicherheitsprüfungen, wenn kein Decision-Modell festgelegt ist.",
  "decision.unit_sec": "s",
} satisfies Record<keyof typeof source, string>;

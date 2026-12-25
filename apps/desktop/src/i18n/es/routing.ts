/**
 * Spanish strings: model router, fallback, and Decision (System One) settings.
 */

import type { routing as source } from "../ru/routing";

export const routing = {
  "routing.title": "Enrutador",
  "routing.lede":
    "Dirige cada mensaje al modelo adecuado automáticamente usando un clasificador rápido y reglas personalizadas.",
  "routing.state_absent": "Sin configurar",
  "routing.state_ready": "Activo · aparece en el selector de modelos como “{name}”",
  "routing.state_broken": "Error: {error}",
  "routing.editor": "Configuración del enrutador (JSON)",
  "routing.save": "Guardar",
  "routing.remove": "Quitar enrutador",
  "routing.saved": "Guardado",
  "routing.next_chat":
    "Se aplica a los nuevos chats. Los chats abiertos conservan su configuración de modelos actual.",
  "routing.default_route": "predeterminada",
  "routing.chip": "Ruta: {route} → {model}",
  "routing.menu_broken": "Error del enrutador: {error}",
  "routing.wizard_title": "Configuración rápida",
  "routing.wizard_lede":
    "Elige tres modelos para generar una configuración inicial: las solicitudes complejas van al modelo potente y el resto al predeterminado. Nada se guarda hasta que hagas clic en Guardar.",
  "routing.wizard_decider": "Modelo clasificador",
  "routing.wizard_default": "Modelo predeterminado",
  "routing.wizard_strong": "Modelo potente",
  "routing.wizard_build": "Generar configuración",
  "routing.wizard_none": "No hay modelos disponibles. Conecta un proveedor primero.",
  "routing.wizard_pick": "Selecciona un modelo",
  "routing.decision_hint":
    "Para mayor velocidad, elige un modelo del servidor Decision configurado arriba.",
  "routing.wizard_overwrite": "¿Reemplazar la configuración actual?",
  "routing.decision_only_hint":
    "Solo hay modelos Decision conectados. Agrega un proveedor de chat para los modelos predeterminado y potente.",
  "fallback.title": "Respaldo de modelos",
  "fallback.lede":
    "Cambia automáticamente al siguiente modelo disponible si el activo falla o alcanza un límite de frecuencia. Se aplica a nuevos chats.",
  "fallback.enable": "Cambiar automáticamente",
  "fallback.enable_hint": "Prueba los modelos de respaldo de arriba abajo cuando falla el modelo activo.",
  "fallback.add": "Agregar modelo",
  "fallback.add_pick": "Selecciona un modelo…",
  "fallback.empty": "La lista está vacía. Agrega al menos un modelo.",
  "fallback.none_available": "Todos los modelos disponibles ya están en la lista.",
  "fallback.no_models": "No hay modelos disponibles. Conecta y actualiza un proveedor primero.",
  "fallback.move_up": "Subir",
  "fallback.move_down": "Bajar",
  "fallback.remove": "Quitar",
  "fallback.chip": "Respaldo → {model}",

  "decision.title": "Modelos Decision (System One)",
  "decision.lede":
    "Modelo de evaluación rápido para revisiones de seguridad en Auto y Computer Use, la herramienta Decision y el enrutamiento de modelos. Se comparte en todos los proyectos.",
  "decision.status_disabled": "Desactivado",
  "decision.status_active": "Activo · {model}",
  "decision.status_unconfigured": "Sin configurar",
  "decision.server_title": "Servidores Decision",
  "decision.server_hint":
    "Servidores locales o en la nube compatibles con el protocolo Decision (/v1/systemone), como Ollama, jev-style, LM Studio, llama.cpp o vLLM. También puedes elegir o marcar un modelo Decision dentro de cualquier proveedor de LLM.",
  "decision.model_title": "Modelo activo",
  "decision.model_hint":
    "Compartido entre la aplicación de escritorio y yaca-cli.",
  "decision.enabled": "Usar modelo Decision",
  "decision.enabled_hint":
    "Revisa la seguridad de las herramientas en Auto y Computer Use y activa la herramienta Decision.",
  "decision.active_model": "Modelo Decision",
  "decision.model_auto": "Automático",
  "decision.resolved_disabled": "Desactivado para nuevos chats",
  "decision.resolved_explicit": "Manual: {model} · {provider}",
  "decision.resolved_router": "Desde la configuración del enrutador: {model} · {provider}",
  "decision.resolved_preset": "Predeterminado del servidor Decision: {model} · {provider}",
  "decision.resolved_missing": "No se encontró el modelo “{model}” en su proveedor. Selecciona otro modelo o actualiza.",
  "decision.resolved_none": "No hay ningún modelo disponible. Actualiza el servidor Decision arriba o selecciona un modelo manualmente.",
  "decision.probe_title": "Probar /v1/systemone",
  "decision.probe_hint":
    "Ejecuta una prueba rápida de sí/no para verificar la compatibilidad con System One y medir la latencia.",
  "decision.probe_run": "Probar",
  "decision.probe_running": "Probando…",
  "decision.probe_badge_systemone": "System One · {ms} ms",
  "decision.probe_badge_chat": "Solo chat · {ms} ms",
  "decision.probe_badge_failed": "Error",
  "decision.probe_ok_detail": "Compatible con /v1/systemone (puntuación {score} en {ms} ms).",
  "decision.probe_chat_detail":
    "No hay endpoint /v1/systemone ({ms} ms). Si está activado, las solicitudes usarán chat completions como respaldo.",
  "decision.params_title": "Parámetros",
  "decision.params_hint":
    "Ajusta el nivel de exigencia de las revisiones de seguridad, los tiempos de espera y el comportamiento de respaldo.",
  "decision.review_threshold": "Umbral de aprobación",
  "decision.review_threshold_hint":
    "Confianza mínima (de 0 a 1) para ejecutar una acción en Auto o Computer Use sin preguntar. Un valor más alto es más estricto (predeterminado: 0.60).",
  "decision.review_timeout": "Tiempo de espera de revisión de seguridad",
  "decision.review_timeout_hint":
    "Te pregunta directamente si el modelo no responde a tiempo (predeterminado: 15 s).",
  "decision.enable_tool": "Herramienta Decision del agente",
  "decision.enable_tool_hint":
    "Permite al agente consultar el modelo Decision para evaluaciones y clasificaciones rápidas.",
  "decision.tool_timeout": "Tiempo de espera de la herramienta Decision",
  "decision.tool_timeout_hint":
    "Tiempo máximo de espera por cada llamada a la herramienta Decision (predeterminado: 30 s).",
  "decision.chat_fallback": "Respaldo con API de chat",
  "decision.chat_fallback_hint":
    "Usar /v1/chat/completions cuando /v1/systemone no esté disponible, o usar el modelo de chat para revisiones de seguridad cuando no haya un modelo Decision configurado.",
  "decision.unit_sec": "s",
} satisfies Record<keyof typeof source, string>;

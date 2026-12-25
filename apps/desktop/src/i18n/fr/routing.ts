/**
 * French strings: model router, fallback, and Decision (System One) settings.
 */

import type { routing as source } from "../ru/routing";

export const routing = {
  "routing.title": "Routeur",
  "routing.lede":
    "Acheminez automatiquement chaque message vers le bon modèle grâce à un classifieur rapide et des règles personnalisées.",
  "routing.state_absent": "Non configuré",
  "routing.state_ready": "Actif · affiché dans le sélecteur de modèles sous le nom «\u00A0{name}\u00A0»",
  "routing.state_broken": "Erreur\u00A0: {error}",
  "routing.editor": "Configuration du routeur (JSON)",
  "routing.save": "Enregistrer",
  "routing.remove": "Supprimer le routeur",
  "routing.saved": "Enregistré",
  "routing.next_chat":
    "S’applique aux nouveaux chats. Les chats ouverts conservent leur configuration de modèles actuelle.",
  "routing.default_route": "par défaut",
  "routing.chip": "Route\u00A0: {route} → {model}",
  "routing.menu_broken": "Erreur du routeur\u00A0: {error}",
  "routing.wizard_title": "Configuration rapide",
  "routing.wizard_lede":
    "Choisissez trois modèles pour générer une configuration de départ\u00A0: les requêtes complexes vont vers le modèle avancé, les autres vers le modèle par défaut. Rien n’est enregistré tant que vous ne cliquez pas sur Enregistrer.",
  "routing.wizard_decider": "Modèle classifieur",
  "routing.wizard_default": "Modèle par défaut",
  "routing.wizard_strong": "Modèle avancé",
  "routing.wizard_build": "Générer la configuration",
  "routing.wizard_none": "Aucun modèle disponible. Connectez d’abord un fournisseur.",
  "routing.wizard_pick": "Sélectionner un modèle",
  "routing.decision_hint":
    "Pour une vitesse optimale, choisissez un modèle du serveur Decision configuré ci-dessus.",
  "routing.wizard_overwrite": "Remplacer la configuration actuelle\u00A0?",
  "routing.decision_only_hint":
    "Seuls des modèles Decision sont connectés. Ajoutez un fournisseur de chat pour les modèles par défaut et avancé.",
  "fallback.title": "Modèles de secours",
  "fallback.lede":
    "Bascule automatiquement vers le modèle disponible suivant si le modèle actif échoue ou atteint une limite de débit. S’applique aux nouveaux chats.",
  "fallback.enable": "Basculer automatiquement",
  "fallback.enable_hint":
    "Essaie les modèles de secours de haut en bas lorsque le modèle actif échoue.",
  "fallback.add": "Ajouter un modèle",
  "fallback.add_pick": "Sélectionner un modèle…",
  "fallback.empty": "La liste est vide. Ajoutez au moins un modèle.",
  "fallback.none_available": "Tous les modèles disponibles figurent déjà dans la liste.",
  "fallback.no_models": "Aucun modèle disponible. Connectez puis actualisez d’abord un fournisseur.",
  "fallback.move_up": "Monter",
  "fallback.move_down": "Descendre",
  "fallback.remove": "Retirer",
  "fallback.chip": "Secours → {model}",

  "decision.title": "Modèles Decision (System One)",
  "decision.lede":
    "Modèle de notation rapide pour les vérifications de sécurité en mode Auto et Computer Use, l’outil Decision et le routage de modèles. Partagé entre tous les projets.",
  "decision.status_disabled": "Désactivé",
  "decision.status_active": "Actif · {model}",
  "decision.status_unconfigured": "Non configuré",
  "decision.server_title": "Serveurs Decision",
  "decision.server_hint":
    "Serveurs locaux ou cloud compatibles avec le protocole Decision (/v1/systemone) tels qu’Ollama, jev-style, LM Studio, llama.cpp ou vLLM. Vous pouvez aussi sélectionner ou marquer un modèle Decision au sein de n’importe quel fournisseur LLM.",
  "decision.model_title": "Modèle actif",
  "decision.model_hint": "Partagé entre l’application desktop et yaca-cli.",
  "decision.enabled": "Utiliser le modèle Decision",
  "decision.enabled_hint":
    "Évalue la sécurité des outils en mode Auto et Computer Use et active l’outil Decision.",
  "decision.active_model": "Modèle Decision",
  "decision.model_auto": "Automatique",
  "decision.resolved_disabled": "Désactivé pour les nouveaux chats",
  "decision.resolved_explicit": "Manuel\u00A0: {model} · {provider}",
  "decision.resolved_router": "Depuis la configuration du routeur\u00A0: {model} · {provider}",
  "decision.resolved_preset": "Par défaut sur le serveur Decision\u00A0: {model} · {provider}",
  "decision.resolved_missing":
    "Le modèle «\u00A0{model}\u00A0» est introuvable chez son fournisseur. Sélectionnez un autre modèle ou actualisez.",
  "decision.resolved_none":
    "Aucun modèle disponible. Actualisez le serveur Decision ci-dessus ou sélectionnez un modèle manuellement.",
  "decision.probe_title": "Tester /v1/systemone",
  "decision.probe_hint":
    "Exécute un test rapide oui/non pour vérifier la prise en charge de System One et mesurer la latence.",
  "decision.probe_run": "Tester",
  "decision.probe_running": "Test en cours…",
  "decision.probe_badge_systemone": "System One · {ms}\u00A0ms",
  "decision.probe_badge_chat": "Chat uniquement · {ms}\u00A0ms",
  "decision.probe_badge_failed": "Échec",
  "decision.probe_ok_detail": "Prend en charge /v1/systemone (score {score} en {ms}\u00A0ms).",
  "decision.probe_chat_detail":
    "Point de terminaison /v1/systemone absent ({ms}\u00A0ms). Les requêtes basculeront vers le chat si le repli est activé.",
  "decision.params_title": "Paramètres",
  "decision.params_hint":
    "Ajustez la rigueur des vérifications de sécurité, les délais d’expiration et le comportement de repli.",
  "decision.review_threshold": "Seuil d’approbation",
  "decision.review_threshold_hint":
    "Indice de confiance minimal (de 0 à 1) pour exécuter une action Auto ou Computer Use sans demander confirmation. Plus la valeur est élevée, plus le contrôle est strict (par défaut\u00A0: 0,60).",
  "decision.review_timeout": "Délai d’évaluation de sécurité",
  "decision.review_timeout_hint":
    "Vous demande confirmation directement si le modèle ne répond pas à temps (par défaut\u00A0: 15\u00A0s).",
  "decision.enable_tool": "Outil Decision pour l’agent",
  "decision.enable_tool_hint":
    "Permet à l’agent de consulter le modèle Decision pour des arbitrages et classifications rapides.",
  "decision.tool_timeout": "Délai de l’outil Decision",
  "decision.tool_timeout_hint":
    "Temps d’attente maximal par appel à l’outil Decision (par défaut\u00A0: 30\u00A0s).",
  "decision.chat_fallback": "Repli sur l’API chat",
  "decision.chat_fallback_hint":
    "Bascule vers /v1/chat/completions lorsque /v1/systemone est indisponible, ou utilise le modèle de chat pour les vérifications de sécurité lorsqu’aucun modèle Decision n’est défini.",
  "decision.unit_sec": "s",
} satisfies Record<keyof typeof source, string>;

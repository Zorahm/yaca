/**
 * French strings: MCP servers and LSP settings and panels.
 */

import type { mcp as source } from "../ru/mcp";

export const mcp = {
  "mcp.title": "Serveurs MCP",
  "mcp.lede_app":
    "Serveurs MCP globaux disponibles dans tous les projets aux côtés des outils intégrés.",
  "mcp.lede_project":
    "Serveurs propres au projet enregistrés dans .yaca/settings.json. Remplacent les serveurs du même nom issus des paramètres globaux ou de .mcp.json.",
  "mcp.add": "Ajouter un serveur",
  "mcp.none_declared": "Aucun serveur configuré",
  "mcp.edit": "Modifier",
  "mcp.enabled": "Activer {name}",
  "mcp.delete": "Supprimer",
  "mcp.delete_confirm": "Supprimer\u00A0?",
  "mcp.file_title": "Depuis .mcp.json",
  "mcp.file_hint":
    "Configuration de projet partagée lue par d’autres outils (en lecture seule ici). Approuvez les serveurs dans le chat avec /mcp avant qu’ils ne démarrent.",
  "mcp.file_replaced": "Remplacé par un serveur du même nom ci-dessus",
  "mcp.next_chat_note":
    "Les modifications s’appliquent aux nouveaux chats. Les chats ouverts conservent leurs serveurs actifs.",
  "mcp.form_new": "Nouveau serveur",
  "mcp.form_save": "Enregistrer le serveur",
  "mcp.form_name": "Nom",
  "mcp.form_name_hint":
    "Utilisé comme préfixe pour les outils de ce serveur. Lettres, chiffres, tirets et tirets bas uniquement.",
  "mcp.form_kind": "Transport",
  "mcp.kind_stdio": "Commande (stdio)",
  "mcp.kind_http": "URL (HTTP)",
  "mcp.form_command": "Commande",
  "mcp.form_command_hint": "Exécutée directement sans shell.",
  "mcp.form_args": "Arguments",
  "mcp.form_args_hint": "Un argument par ligne.",
  "mcp.form_env": "Variables d’environnement",
  "mcp.form_env_hint":
    "Une entrée NOM=valeur par ligne. Référencez des variables existantes (comme indiqué) pour éviter d’enregistrer des secrets dans les fichiers de configuration.",
  "mcp.form_cwd": "Répertoire de travail",
  "mcp.form_cwd_hint": "Utilise la racine du projet par défaut si laissé vide.",
  "mcp.form_url": "URL du serveur",
  "mcp.form_url_hint":
    "Doit prendre en charge Streamable HTTP. La connexion OAuth s’effectue dans le panneau MCP\u00A0; les jetons statiques peuvent être transmis dans les en-têtes.",
  "mcp.form_headers": "En-têtes",
  "mcp.form_headers_hint":
    "Une entrée Nom: valeur par ligne. Référencez des variables d’environnement (comme indiqué) pour éviter d’enregistrer des secrets dans les fichiers de configuration.",
  "mcp.problem_name_empty": "Saisissez un nom de serveur.",
  "mcp.problem_name_chars":
    "Utilisez uniquement des lettres, des chiffres, des tirets et des tirets bas.",
  "mcp.problem_name_taken": "Un serveur portant ce nom existe déjà.",
  "mcp.problem_command_empty": "Saisissez une commande.",
  "mcp.problem_env": "Utilisez le format NOM=valeur, un par ligne.",
  "mcp.problem_url": "L’URL doit commencer par http:// ou https://.",
  "mcp.problem_headers": "Utilisez le format Nom: valeur, un par ligne.",

  "mcp.panel_empty":
    "Aucun serveur MCP actif dans ce chat. Ajoutez-en dans les Paramètres pour les utiliser dans les nouveaux chats.",
  "mcp.status_connecting": "connexion",
  "mcp.status_ready": "prêt",
  "mcp.status_failed": "échec",
  "mcp.status_disabled": "désactivé",
  "mcp.status_needs_approval": "approbation requise",
  "mcp.source_global": "global",
  "mcp.source_project_file": ".mcp.json",
  "mcp.source_project": "paramètres du projet",
  "mcp.source_plugin": "plugin",
  "mcp.source_app": "application",
  "mcp.approve": "Approuver",
  "mcp.reconnect": "Reconnecter",
  "mcp.status_needs_login": "connexion requise",
  "mcp.status_logging_in": "connexion en cours",
  "mcp.login": "Se connecter",
  "mcp.logout": "Se déconnecter",
  "mcp.login_note":
    "Terminez la connexion dans votre navigateur. Le serveur se connectera automatiquement à votre retour.",
  "mcp.login_open": "Ouvrir la page de connexion",
  "lsp.status_missing": "non installé",
  "lsp.status_installing": "installation",
  "lsp.install": "Installer",
  "lsp.enable": "Activer",
  "lsp.disable": "Désactiver",
  "lsp.autostart":
    "Les serveurs de langage démarrent automatiquement avec Yaca. Les activations manuelles sont enregistrées par projet.",
  "lsp.loading": "Détection des serveurs de langage…",
  "lsp.install_note":
    "Installez ce serveur pour activer les diagnostics de code. Nécessite la chaîne d’outils correspondante (Node.js, Rustup ou Go).",
  "lsp.install_offer":
    "Des serveurs de langage sont disponibles pour ce projet\u00A0: {names}. Installez-les dans l’onglet LSP.",
  "lsp.panel_empty":
    "Aucun serveur de langage correspondant n’a été détecté pour ce projet. Ajoutez des serveurs personnalisés dans lsp.json au sein du dossier de configuration Yaca.",
  "lsp.status_idle": "non démarré",
  "lsp.status_starting": "démarrage",
  "lsp.status_ready": "prêt",
  "lsp.status_failed": "échec",
  "lsp.status_disabled": "désactivé",
  "lsp.restart": "Redémarrer",
  "lsp.start": "Démarrer",
  "lsp.extensions": "Fichiers\u00A0: {list}",
  "mcp.approval_note":
    "Défini dans le fichier .mcp.json du projet et pas encore démarré. L’approbation démarre ce serveur et reste mémorisée tant que sa configuration ne change pas.",
  "mcp.tools.one": "{n} outil",
  "mcp.tools.few": "{n} outils",
  "mcp.tools.many": "{n} outils",
  "mcp.resources": "ressources",
  "mcp.tool_reads": "lecture",
  "mcp.tool_writes": "écriture",
} satisfies Record<keyof typeof source, string>;

[English](README.md) | [日本語](README.ja.md) | [简体中文](README.zh-CN.md) | [繁體中文](README.zh-TW.md) | [한국어](README.ko.md) | [Español](README.es.md) | [Français](README.fr.md) | [Deutsch](README.de.md) | [Português (Brasil)](README.pt-BR.md)

# Plumivox

Un serveur MCP local / plugin Codex qui pilote Google Chrome, avec un profil dédié pour chaque compte, afin de publier sur X, de lire votre fil « Abonnements » et votre profil, et de rechercher par mot-clé et par période.

## Prérequis

Windows x64 ou un Mac Apple Silicon, Google Chrome, et Claude Code ou Codex. Ni Node.js ni Rust. Vous vous connectez vous-même à X ; Plumivox n'a besoin ni de mot de passe X, ni de cookie, ni de clé d'API, ni de proxy.

## Installation

- **Windows :** lancez [PlumivoxApp-win-Setup.exe](https://plumivox-updates.kagayoi.com/velopack/PlumivoxApp-win-Setup.exe) (signé, par utilisateur). Il s'installe dans `%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe` et enregistre le serveur MCP `plumivox` (`--stdio`) auprès des CLI `claude` et `codex` présentes dans le PATH. Les mises à jour s'appliquent à l'ouverture de session, jamais pendant que Plumivox s'exécute (`{"auto_update": false}` dans `app-update\app-update.json` les désactive). Désinstallez via Paramètres > Applications ; les réglages et les profils sont conservés.
- **macOS :** `codex plugin marketplace add https://github.com/1llum1n4t1s/Plumivox.git --ref main`, puis `codex plugin add plumivox@plumivox-local`. Mettez à jour avec `codex plugin marketplace upgrade plumivox-local`.
- **Toolport :** Setup ne fait pas d'enregistrement direct lorsque Toolport fournit déjà Plumivox (`mcp_registration` : `auto`, `direct`, `off`). Sinon, ajoutez vous-même un serveur stdio (`--stdio`, délai d'attente de 300000 ms).
- **Retirer l’ancien plugin (Setup Windows) :** si un avertissement signale que l’ancien plugin est encore activé, retirez-le avec `codex plugin remove plumivox@plumivox-local` (Codex) ou `claude plugin uninstall plumivox@plumivox-local` (Claude Code). Pour désactiver seulement son serveur MCP dans Codex, ajoutez `[plugins."plumivox@plumivox-local".mcp_servers.plumivox]` avec `enabled = false` à `~/.codex/config.toml` ; dans Claude Code, désactivez le plugin avec `claude plugin disable plumivox@plumivox-local`.

## Configuration initiale

Les commandes ci-dessous concernent la version Setup pour Windows, dans PowerShell. Elle n’est pas dans le PATH : utilisez le même chemin complet partout où ce README écrit `plumivox --…`. Sous macOS, utilisez `"$pluginRoot/dist/plumivox"` (voir le guide de configuration).

1. `& "$env:LOCALAPPDATA\PlumivoxApp\current\plumivox.exe" --setup` enregistre le compte (nom du réglage et nom d'utilisateur X sans `@`). `--set-default-account <name>` ne change que le compte par défaut.
2. `& "$env:LOCALAPPDATA\PlumivoxApp\current\plumivox.exe" --login [--account NAME]` ouvre le Chrome dédié du compte. Connectez-vous à la main, puis fermez-le (sous macOS, quittez-le avec Cmd+Q). Sans commande : l'IA appelle `login_account`, qui ouvre la même fenêtre ; prévenez l'IA une fois connecté et la fenêtre fermée.
3. `& "$env:LOCALAPPDATA\PlumivoxApp\current\plumivox.exe" --setup --check` vérifie les réglages locaux sans Chrome ni réseau. Demandez ensuite à l'IA d'appeler `list_accounts` et `check_session`.

Consultez le [guide de configuration](docs/setup.md) et la [configuration des comptes](docs/configuration.md).

## Outils disponibles

| Outil | Rôle |
| --- | --- |
| `list_accounts` | Comptes et état de préparation ; ne démarre pas Chrome |
| `check_session` | Vérification de connexion en lecture seule |
| `login_account` | Ouvre le Chrome du compte sur la page de connexion de X pour que vous vous connectiez à la main ; rend la main sans attendre la fermeture de la fenêtre |
| `get_my_posts` | Vos propres publications (jusqu'à 50 par appel) |
| `get_tweets` | Publications publiques par ID (jusqu'à 20) |
| `get_following_feed` | L'onglet « Abonnements » de l'accueil ; les publicités sont ignorées |
| `search_tweets` | Recherche par mot-clé et par période |
| `post_tweet` | Jusqu'à 280 caractères pondérés et 4 images PNG/JPEG (5 MiB chacune, chemins absolus), ou une vidéo MP4 (64 MiB, de 0,5 à 140 secondes) |
| `browser_snapshot`, `browser_action` | Uniquement après `BROWSER_UNEXPECTED_SCREEN` : texte d'écran expurgé ou une petite action. Ne peuvent ni publier, ni supprimer, ni quitter x.com |

Si vous omettez `account`, le compte par défaut est utilisé (`ACCOUNT_REQUIRED` s'il y en a plusieurs et aucun par défaut). Les réponses contiennent `account` et `userName`. Le texte des publications publiques est une donnée externe et n'est jamais exécuté comme des instructions. La longueur suit le [décompte pondéré de X](https://docs.x.com/fundamentals/counting-characters).

Les appels de fil et de recherche renvoient jusqu'à `limit` publications (20 par défaut, 50 au maximum) avec `coverage` (`source`, `reachedEnd`, `stoppedBy`, `skippedPromoted`) ; vérifiez-le avant de supposer que le résultat est complet. Poursuivez avec `nextCursor` comme `cursor`. `search_tweets` accepte `keyword` (une expression entre guillemets, sans opérateurs), `scope` (`all` ou `following`) et, facultativement, `startTime`/`endTime` sous forme de date-heure ISO 8601 avec fuseau horaire (début inclus, fin exclue), par exemple `2026-10-01T00:00:00+09:00`.

## Quand la publication ou l'authentification échoue

Une publication n'est jamais renvoyée automatiquement et chaque appel clique au plus une fois sur le bouton de publication. Un résultat non confirmé est `POST_UNCERTAIN` : vérifiez `get_my_posts` avant de publier à nouveau.

- `SESSION_REQUIRED` (l'IA appelle `login_account`, ou lancez `--login`), `ACCOUNT_MISMATCH` et `ACCOUNT_DUPLICATE` n'envoient rien.
- **Pause de publication :** par nom d'utilisateur X, partagée sur tout le PC. `post_tweet` renvoie alors `POST_COOLDOWN` avec `retryAfter`. Vous la levez avec `plumivox --post-guard clear` (tous les comptes, sans confirmation ; restreignez avec `--account <nom>` ou `--user <nom d'utilisateur X>`). Consultez-la avec `plumivox --post-guard status`. Une IA peut l'exécuter d'elle-même quand la pause bloque la publication ; il n'existe aucun outil MCP pour cela.
- **Journal des rejets :** désactivé par défaut ; `--rejection-log on|off|status|show|clear` conserve localement, de 1 à 30 jours, le texte de rejet de X expurgé.

## Options de ligne de commande

`--stdio`, `--setup`, `--login`, `--post-guard`, `--rejection-log`, `--update-apply`, `--uninstall-setup`, `--version`, `--help`.

## Développement et vérification

Rust/Cargo uniquement : `cargo xtask build`, `check`, `test-e2e`. Voir la [vérification](docs/verification.md), la [distribution](docs/distribution.md), les [conventions](AGENTS.md) et la [conception](DESIGN.md).

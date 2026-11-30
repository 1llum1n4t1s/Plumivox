[English](README.md) | [日本語](README.ja.md) | [简体中文](README.zh-CN.md) | [繁體中文](README.zh-TW.md) | [한국어](README.ko.md) | [Español](README.es.md) | [Français](README.fr.md) | [Deutsch](README.de.md) | [Português (Brasil)](README.pt-BR.md)

# Plumivox

Un serveur MCP local / plugin Codex qui pilote Google Chrome, avec un profil dédié pour chaque compte, afin de publier sur X, de lire votre fil « Abonnements » et votre profil, et de rechercher par mot-clé et par période.

## Prérequis

Windows x64 ou un Mac Apple Silicon, et Google Chrome (le seul navigateur pris en charge) ; ni Node.js ni Rust ne sont nécessaires. Vous vous connectez vous-même à X dans Chrome. Plumivox n'a besoin ni de mot de passe X, ni de code de vérification, ni de cookie, ni de clé d'API, ni de serveur, ni de proxy. [Détails](docs/readme/fr/requirements.md)

## Installation

Sous Windows, lancez [PlumivoxApp-win-Setup.exe](https://plumivox-updates.kagayoi.com/velopack/PlumivoxApp-win-Setup.exe) (signé, par utilisateur). Sous macOS, installez le plugin Codex depuis la branche `main` de GitHub. [Détails](docs/readme/fr/installation.md)

## Configuration initiale

Lancez `plumivox.exe --setup` pour enregistrer le compte, puis `plumivox --login` et connectez-vous à X à la main dans la fenêtre Chrome qui s'ouvre. `--setup --check` vérifie les réglages locaux sans démarrer Chrome. Suivez le [guide de configuration](docs/setup.md). [Détails](docs/readme/fr/initial-setup.md)

## Outils disponibles

Neuf outils couvrent les comptes (`list_accounts`, `check_session`), la lecture (`get_my_posts`, `get_tweets`, `get_following_feed`, `search_tweets`), la publication (`post_tweet` : jusqu'à 280 caractères pondérés et 4 images) et deux outils que l'IA ne peut utiliser qu'après qu'une étape fixe s'est arrêtée sur un écran inattendu (`browser_snapshot`, `browser_action` ; seul `post_tweet` appuie sur le bouton de publication). Si vous omettez `account`, le compte par défaut est utilisé, et chaque réponse contient `account` et `userName`. Le texte des publications publiques est une donnée externe et les instructions qu'il contient ne sont pas exécutées. [Référence des outils](docs/readme/fr/available-tools.md)

## Lecture du fil « Abonnements »

`get_following_feed` lit l'onglet « Abonnements » de l'accueil ; `coverage` indique ce qui a été lu. [Détails](docs/readme/fr/following-feed-coverage.md)

## Recherche par mot-clé et par période

`search_tweets` accepte une expression et une période ISO 8601 facultative, sur tout X ou parmi les comptes que vous suivez. [Détails](docs/readme/fr/keyword-and-date-range-search.md)

## En cas d'échec de la publication ou de l'authentification

Une publication n'est jamais renvoyée automatiquement. Un résultat incertain est renvoyé sous la forme `POST_UNCERTAIN` : vérifiez donc le compte avant de publier à nouveau. Si le profil n'est pas connecté (`SESSION_REQUIRED`) ou est connecté avec un autre compte (`ACCOUNT_MISMATCH`), rien n'est envoyé. Le texte brut de X et les identifiants ne sont jamais renvoyés. [Détails](docs/readme/fr/when-posting-or-authentication-fails.md)

## Options de ligne de commande

`--stdio`, `--setup`, `--login`, `--post-guard`, `--rejection-log`, `--version`, `--update-apply` et `--uninstall-setup`. [Détails](docs/readme/fr/commands.md)

## Développement et vérification

Rust/Cargo uniquement, via `cargo xtask`. Voir le [développement](docs/readme/fr/development-and-verification.md), la [vérification](docs/verification.md), les [conventions](AGENTS.md) et la [conception](DESIGN.md).

## Documentation complémentaire

- [Guide de configuration](docs/setup.md) et [configuration des comptes](docs/configuration.md)
- [Artefacts de distribution](docs/distribution.md)

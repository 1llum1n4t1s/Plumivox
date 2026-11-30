# Prérequis

- Windows x64 ou un Mac Apple Silicon (macOS ARM64). Le serveur MCP lui-même est un exécutable natif écrit en Rust ; vous n'avez donc pas besoin d'installer Node.js ni Rust.
- Google Chrome. C'est le seul navigateur pris en charge (sans lui, les appels échouent avec `BROWSER_UNAVAILABLE`). Plumivox utilise un dossier distinct (un profil dédié) pour chaque compte ; vos connexions et extensions Chrome habituelles ne sont donc jamais touchées.
- Claude Code ou Codex, comme client MCP.
- Un compte X auquel vous pouvez vous connecter. Vous vous connectez vous-même, dans une fenêtre Chrome que Plumivox ouvre avec `plumivox --login`.
- La configuration initiale sous Windows et macOS utilise l'exécutable fourni. PowerShell 7 (`pwsh`) n'est pas requis.

Plumivox n'a pas besoin de votre mot de passe X, de codes de vérification ou de cookies, ni d'une clé d'API, d'un contrat d'API tierce, d'un serveur ou d'un proxy, et ne les conserve ni ne les demande. La lecture et la publication s'exécutent dans un Chrome en arrière-plan (sans fenêtre), fermé ensuite.

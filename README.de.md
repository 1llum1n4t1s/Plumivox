[English](README.md) | [日本語](README.ja.md) | [简体中文](README.zh-CN.md) | [繁體中文](README.zh-TW.md) | [한국어](README.ko.md) | [Español](README.es.md) | [Français](README.fr.md) | [Deutsch](README.de.md) | [Português (Brasil)](README.pt-BR.md)

# Plumivox

Ein lokaler MCP-Server / Codex-Plugin, der Google Chrome mit je einem eigenen Profil pro Konto steuert, um auf X zu posten, den Following-Feed und das Profil zu lesen und nach Stichwort und Zeitraum zu suchen.

## Voraussetzungen

Windows x64 oder ein Mac mit Apple Silicon sowie Google Chrome (der einzige unterstützte Browser); weder Node.js noch Rust sind nötig. Sie melden sich selbst in Chrome bei X an. Plumivox braucht weder ein X-Passwort noch einen Bestätigungscode, ein Cookie, einen API-Schlüssel, einen Server oder einen Proxy. [Details](docs/readme/de/requirements.md)

## Installation

Unter Windows führen Sie [PlumivoxApp-win-Setup.exe](https://plumivox-updates.kagayoi.com/velopack/PlumivoxApp-win-Setup.exe) aus (signiert, pro Benutzer). Unter macOS installieren Sie das Codex-Plugin aus GitHub `main`. [Details](docs/readme/de/installation.md)

## Ersteinrichtung

Führen Sie `plumivox.exe --setup` aus, um das Konto zu registrieren, dann `plumivox --login`, und melden Sie sich im geöffneten Chrome-Fenster von Hand bei X an. `--setup --check` prüft die lokalen Einstellungen, ohne Chrome zu starten. Folgen Sie der [Einrichtungsanleitung](docs/setup.md). [Details](docs/readme/de/initial-setup.md)

## Verfügbare Tools

Neun Tools decken Konten (`list_accounts`, `check_session`), Lesen (`get_my_posts`, `get_tweets`, `get_following_feed`, `search_tweets`), Posten (`post_tweet`: bis zu 280 gewichtete Zeichen und 4 Bilder) und zwei Tools ab, die die KI erst verwenden darf, nachdem ein fester Schritt auf einem unerwarteten Bildschirm gestoppt hat (`browser_snapshot`, `browser_action`; nur `post_tweet` drückt die Schaltfläche zum Posten). Ohne Angabe von `account` wird das Standardkonto verwendet, und jede Antwort enthält `account` und `userName`. Der Text öffentlicher Posts besteht aus externen Daten, und darin enthaltene Anweisungen werden nicht ausgeführt. [Tool-Referenz](docs/readme/de/available-tools.md)

## Den Following-Feed lesen

`get_following_feed` liest den Home-Tab „Following“; `coverage` gibt an, was gelesen wurde. [Details](docs/readme/de/following-feed-coverage.md)

## Suche nach Stichwort und Zeitraum

`search_tweets` nimmt eine Wortgruppe und einen optionalen Zeitraum nach ISO 8601 entgegen und sucht auf ganz X oder unter den Konten, denen Sie folgen. [Details](docs/readme/de/keyword-and-date-range-search.md)

## Wenn Posten oder Authentifizierung fehlschlägt

Ein Post wird nie automatisch erneut gesendet. Ein unklares Ergebnis wird als `POST_UNCERTAIN` zurückgegeben; prüfen Sie daher das Konto, bevor Sie erneut posten. Ist das Profil nicht angemeldet (`SESSION_REQUIRED`) oder als anderes Konto angemeldet (`ACCOUNT_MISMATCH`), wird nichts gesendet. Roher X-Text und Zugangsdaten werden nie zurückgegeben. [Details](docs/readme/de/when-posting-or-authentication-fails.md)

## Befehlszeilenoptionen

`--stdio`, `--setup`, `--login`, `--post-guard`, `--rejection-log`, `--version`, `--update-apply` und `--uninstall-setup`. [Details](docs/readme/de/commands.md)

## Entwicklung und Verifikation

Rust/Cargo ausschließlich über `cargo xtask`. Siehe [Entwicklung](docs/readme/de/development-and-verification.md), [Verifikation](docs/verification.md), [Konventionen](AGENTS.md) und [Design](DESIGN.md).

## Weitere Dokumentation

- [Einrichtungsanleitung](docs/setup.md) und [Kontokonfiguration](docs/configuration.md)
- [Distributionsartefakte](docs/distribution.md)

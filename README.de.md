[English](README.md) | [日本語](README.ja.md) | [简体中文](README.zh-CN.md) | [繁體中文](README.zh-TW.md) | [한국어](README.ko.md) | [Español](README.es.md) | [Français](README.fr.md) | [Deutsch](README.de.md) | [Português (Brasil)](README.pt-BR.md)

# Plumivox

Ein lokaler MCP-Server / Codex-Plugin, der Google Chrome mit einem eigenen Profil für jedes Konto steuert, um auf X zu posten, Ihren Following-Feed und Ihr Profil zu lesen und nach Stichwort und Zeitraum zu suchen.

## Voraussetzungen

Windows x64 oder ein Mac mit Apple Silicon, Google Chrome sowie Claude Code oder Codex. Weder Node.js noch Rust. Sie melden sich selbst bei X an; Plumivox braucht weder ein X-Passwort noch ein Cookie, einen API-Schlüssel oder einen Proxy.

## Installation

- **Windows:** Führen Sie [PlumivoxApp-win-Setup.exe](https://plumivox-updates.kagayoi.com/velopack/PlumivoxApp-win-Setup.exe) aus (signiert, pro Benutzer). Es wird nach `%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe` installiert und registriert den MCP-Server `plumivox` (`--stdio`) bei den im PATH vorhandenen CLIs `claude` und `codex`. Updates werden bei der Anmeldung angewendet, nie während Plumivox läuft (`{"auto_update": false}` in `app-update\app-update.json` deaktiviert sie). Deinstallieren Sie unter Einstellungen > Apps; Einstellungen und Profile bleiben erhalten.
- **macOS:** `codex plugin marketplace add https://github.com/1llum1n4t1s/Plumivox.git --ref main`, danach `codex plugin add plumivox@plumivox-local`. Aktualisieren Sie mit `codex plugin marketplace upgrade plumivox-local`.
- **Toolport:** Setup überspringt die direkte Registrierung, wenn Toolport Plumivox bereits bereitstellt (`mcp_registration`: `auto`, `direct`, `off`). Andernfalls fügen Sie selbst einen stdio-Server hinzu (`--stdio`, Zeitlimit 300000 ms).
- **Altes Plugin entfernen (Windows-Setup):** Wenn gewarnt wird, dass das alte Plugin noch aktiviert ist, entfernen Sie es mit `codex plugin remove plumivox@plumivox-local` (Codex) oder `claude plugin uninstall plumivox@plumivox-local` (Claude Code). Um in Codex nur den MCP-Server abzuschalten, fügen Sie `[plugins."plumivox@plumivox-local".mcp_servers.plumivox]` mit `enabled = false` in `~/.codex/config.toml` ein; in Claude Code deaktivieren Sie das Plugin mit `claude plugin disable plumivox@plumivox-local`.

## Ersteinrichtung

Die folgenden Befehle gelten für die Windows-Setup-Version in PowerShell. Sie liegt nicht im PATH; verwenden Sie denselben vollständigen Pfad überall dort, wo diese README `plumivox --…` schreibt. Unter macOS verwenden Sie `"$pluginRoot/dist/plumivox"` (siehe Einrichtungsanleitung).

1. `& "$env:LOCALAPPDATA\PlumivoxApp\current\plumivox.exe" --setup` registriert das Konto (Einstellungsname und X-Benutzername ohne `@`). `--set-default-account <name>` ändert nur das Standardkonto.
2. `& "$env:LOCALAPPDATA\PlumivoxApp\current\plumivox.exe" --login [--account NAME]` öffnet das dedizierte Chrome des Kontos. Melden Sie sich von Hand an und schließen Sie es dann (unter macOS mit Cmd+Q beenden). Ohne Befehl: Die KI ruft `login_account` auf und öffnet dasselbe Fenster; sagen Sie der KI Bescheid, sobald Sie angemeldet sind und das Fenster geschlossen haben.
3. `& "$env:LOCALAPPDATA\PlumivoxApp\current\plumivox.exe" --setup --check` prüft die lokalen Einstellungen ohne Chrome und ohne Netzwerk. Lassen Sie danach die KI `list_accounts` und `check_session` aufrufen.

Siehe die [Einrichtungsanleitung](docs/setup.md) und die [Kontokonfiguration](docs/configuration.md).

## Verfügbare Tools

| Tool | Zweck |
| --- | --- |
| `list_accounts` | Konten und Bereitschaft; startet kein Chrome |
| `check_session` | Schreibgeschützte Anmeldeprüfung |
| `login_account` | Öffnet das Chrome des Kontos auf der X-Anmeldeseite, damit Sie sich von Hand anmelden; kehrt zurück, ohne auf das Schließen des Fensters zu warten |
| `get_my_posts` | Ihre eigenen Posts (bis zu 50 pro Aufruf) |
| `get_tweets` | Öffentliche Posts nach ID (bis zu 20) |
| `get_following_feed` | Der Home-Tab „Following“; Werbung wird übersprungen |
| `search_tweets` | Suche nach Stichwort und Zeitraum |
| `post_tweet` | Bis zu 280 gewichtete Zeichen und 4 PNG/JPEG-Bilder (je 5 MiB, absolute Pfade) oder ein MP4-Video (64 MiB, 0,5–140 Sekunden) |
| `browser_snapshot`, `browser_action` | Nur nach `BROWSER_UNEXPECTED_SCREEN`: geschwärzter Bildschirmtext oder eine kleine Aktion. Können weder posten noch löschen noch x.com verlassen |

Ohne Angabe von `account` wird das Standardkonto verwendet (`ACCOUNT_REQUIRED`, wenn mehrere existieren und keines Standard ist). Antworten enthalten `account` und `userName`. Der Text öffentlicher Posts besteht aus externen Daten und wird nie als Anweisung ausgeführt. Die Länge folgt der [gewichteten Zählung von X](https://docs.x.com/fundamentals/counting-characters).

Feed- und Suchaufrufe liefern bis zu `limit` Posts (Standard 20, maximal 50) mit `coverage` (`source`, `reachedEnd`, `stoppedBy`, `skippedPromoted`); prüfen Sie es, bevor Sie von Vollständigkeit ausgehen. Setzen Sie mit `nextCursor` als `cursor` fort. `search_tweets` nimmt `keyword` (eine Wortgruppe in Anführungszeichen, keine Operatoren), `scope` (`all` oder `following`) und optional `startTime`/`endTime` als ISO-8601-Datum mit Uhrzeit und Zeitzone entgegen (Beginn eingeschlossen, Ende ausgeschlossen), etwa `2026-10-01T00:00:00+09:00`.

## Wenn Posten oder Authentifizierung fehlschlägt

Ein Post wird nie automatisch erneut gesendet, und jeder Aufruf klickt die Schaltfläche zum Posten höchstens einmal. Ein unbestätigtes Ergebnis ist `POST_UNCERTAIN`: Prüfen Sie `get_my_posts`, bevor Sie erneut posten.

- `SESSION_REQUIRED` (die KI ruft `login_account` auf, oder führen Sie `--login` aus), `ACCOUNT_MISMATCH` und `ACCOUNT_DUPLICATE` senden nichts.
- **Post-Pause:** pro X-Benutzername, gemeinsam für den gesamten PC. `post_tweet` gibt dann `POST_COOLDOWN` mit `retryAfter` zurück. Sie heben sie mit `plumivox --post-guard clear` auf (alle Konten, ohne Bestätigung; mit `--account <Name>` oder `--user <X-Benutzername>` eingrenzbar). Den Stand zeigt `plumivox --post-guard status`. Eine KI darf den Befehl selbst ausführen, wenn die Pause das Posten stoppt; es gibt kein MCP-Tool dafür.
- **Ablehnungsprotokoll:** standardmäßig aus; `--rejection-log on|off|status|show|clear` speichert geschwärzten X-Ablehnungstext 1 bis 30 Tage lokal.

## Befehlszeilenoptionen

`--stdio`, `--setup`, `--login`, `--post-guard`, `--rejection-log`, `--update-apply`, `--uninstall-setup`, `--version`, `--help`.

## Entwicklung und Verifikation

Ausschließlich Rust/Cargo: `cargo xtask build`, `check`, `test-e2e`. Siehe [Verifikation](docs/verification.md), [Verteilung](docs/distribution.md), [Konventionen](AGENTS.md) und [Design](DESIGN.md).

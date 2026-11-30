# Installation

## Windows: Installation mit Setup (empfohlen)

1. Laden Sie [PlumivoxApp-win-Setup.exe](https://plumivox-updates.kagayoi.com/velopack/PlumivoxApp-win-Setup.exe) herunter und führen Sie die Datei aus. Sie wird pro Benutzer installiert und erfordert keine Administratorrechte. Setup ist vom Autor codesigniert (`Open Source Developer Yuichiro Shinozaki`).
2. Es wird nach `%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe` installiert, und wenn die CLIs `claude` und `codex` im PATH liegen, registriert es den MCP-Server `plumivox` (Argument `--stdio`) automatisch bei Claude Code (pro Benutzer) und bei Codex. Wurden die CLIs nicht gefunden, installieren Sie sie später; die Registrierung erfolgt bei Ihrer nächsten Anmeldung oder wenn Sie Plumivox über das Startmenü starten.
3. Folgen Sie der direkt nach der Installation angezeigten Anleitung: Führen Sie `"%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe" --setup` in einem Terminal aus, um die [Ersteinrichtung](initial-setup.md) abzuschließen, zu der die Anmeldung bei X in Chrome gehört. Claude Code und Codex können Plumivox ab neuen Sitzungen nutzen.

## Als Plugin installieren (macOS / frühere Methode)

Verwenden Sie diese Methode unter macOS (Apple Silicon), bis die Distribution per Setup beginnt; sie funktioniert auch unter Windows weiterhin.

Installieren Sie vom neuesten Commit auf `main` des GitHub-Repositorys. Es verweist nicht auf Ihren Entwicklungs-Clone und ist weder an ein Tag noch an eine Commit-SHA gebunden.

```powershell
codex plugin marketplace add https://github.com/1llum1n4t1s/Plumivox.git --ref main
codex plugin add plumivox@plumivox-local
```

`plumivox-local` ist die Marketplace-Kennung. Da das Plugin `dist/plumivox.exe` für Windows x64 und `dist/plumivox` (ARM64) für Macs mit Apple Silicon enthält, müssen Sie weder Abhängigkeiten installieren noch MCP-Einstellungen von Hand ergänzen. Die Entwicklungs-CI legt die verifizierten Artefakte in Cloudflare R2 ab; das [Verfahren zum Ablegen und Abrufen der Artefakte](../../distribution.md) ist für Entwickler gedacht, und Plugin-Nutzer benötigen keine R2-Einstellungen.

Zum Aktualisieren holen Sie den neuesten Stand von `main` und starten dann Codex neu, um ihn zu laden. Prüfen Sie die Version unter `installed` in der Liste; führen Sie `add` für ein bereits installiertes Plugin nicht erneut aus.

```powershell
codex plugin marketplace upgrade plumivox-local
codex plugin list --marketplace plumivox-local --json
```

Wie man sich aus GitHub registriert und aktualisiert, steht in der [Codex-Plugin-Dokumentation](https://developers.openai.com/plugins/build/plugins#add-a-marketplace-from-the-cli).

## Updates und Deinstallation (Windows Setup)

Updates erfolgen automatisch. Solange der MCP-Server läuft, lädt er neue Versionen von R2 (`https://plumivox-updates.kagayoi.com/velopack/`) herunter und wendet sie bei der Anmeldung am Computer an, und zwar nur, wenn Plumivox nicht läuft; läuft es, wartet das Update bis zur nächsten Anmeldung, und nichts wird zwangsweise beendet. Vor dem Anwenden wird der Signierer überprüft. Um automatische Updates zu deaktivieren, setzen Sie `%LOCALAPPDATA%\Kagayoi\Plumivox\app-update\app-update.json` auf `{"auto_update": false}`. Aktivitäten werden in `app-update.log` im selben Ordner protokolliert.

Zum Deinstallieren wählen Sie Plumivox unter Einstellungen > Apps aus. Dadurch werden nur die `plumivox`-Registrierungen von Claude Code und Codex, die auf diese Installation zeigen, sowie die Registrierung für das Update bei der Anmeldung entfernt. Der Datenordner für Einstellungen und Profile (`%LOCALAPPDATA%\Kagayoi\Plumivox`, der die dedizierten Chrome-Profile enthält) bleibt erhalten, ebenso der Server `plumivox` in Toolport, den Sie selbst entfernen. Um vorab nur die Registrierungen zu entfernen, prüfen Sie den Plan mit `plumivox.exe --uninstall-setup` und führen ihn mit `--uninstall-setup --apply` aus.

## Vom Plugin zu Setup wechseln

Setup ersetzt eine gleichnamige `plumivox`-Registrierung, die auf das `dist` des alten Plugins oder Ähnliches zeigt, durch eine, die auf den Installationsort zeigt. Der vom Plugin selbst bereitgestellte MCP-Server (`plumivox@plumivox-local`) ist eine eigene Registrierung. Um zu vermeiden, dass Plumivox über zwei Wege gestartet wird, schalten Sie das Plugin aus oder entfernen Sie es: In Codex fügen Sie `enabled = false` wie unten gezeigt hinzu (oder entfernen das Plugin); in Claude Code deaktivieren oder deinstallieren Sie es über `/plugin`. Codex bevorzugt eine gleichnamige Registrierung gegenüber dem MCP des Plugins, Claude Code kann jedoch beide starten.

Setup ändert niemals die Einstellungen von Codex oder Claude Code oder die Registrierungen in Toolport; es warnt nur (in der Anleitung, die beim Start von Plumivox angezeigt wird, in `app-update.log` und als `legacyPlugins` in `app-update\setup-registration.json`).

## Plumivox über Toolport verwenden

Sie können nur den MCP-Server in Toolport registrieren. Plumivox ändert keine Toolport-Registrierungen, fügen Sie diesen stdio-Server daher selbst hinzu. Verwenden Sie weder einen Entwicklungs-Clone noch einen versionierten Installations-Cache.

- Name: `plumivox`
- Befehl: Setup-Version: `%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe` (aufgelöst; `current` bleibt bei Updates gleich; kopieren Sie die ausführbare Datei nicht an einen anderen Ort, denn eine Kopie wird nie aktualisiert). Plugin-Version: `<abgerufenes Stammverzeichnis>/dist/plumivox.exe` (Windows) oder `<abgerufenes Stammverzeichnis>/dist/plumivox` (macOS), wobei das Stammverzeichnis von `codex plugin marketplace list` für `plumivox-local` angezeigt wird
- Argumente: `--stdio`
- Arbeitsverzeichnis: Ihr Home-Verzeichnis
- Anfrage-Timeout: 300000 Millisekunden (Browser-Lesevorgänge können eine Weile dauern)

Aktivieren Sie ihn in dem Toolport-Profil, das Codex verwendet, bestätigen Sie die 9 Tools mit `toolport_search_tools` und `server="plumivox"`, rufen Sie `list_accounts` auf und deaktivieren Sie dann die direkte Verbindung. Lassen Sie bei der Plugin-Version das Plugin für seinen Setup-Skill aktiviert, fügen Sie Folgendes zur `config.toml` von Codex hinzu und starten Sie Codex neu:

```toml
[plugins."plumivox@plumivox-local".mcp_servers.plumivox]
enabled = false
```

Um die Plugin-Version zu aktualisieren, deaktivieren Sie zuerst `plumivox` in Toolport, damit die ausführbare Datei nicht gesperrt ist, führen Sie `codex plugin marketplace upgrade plumivox-local` aus und aktivieren Sie es wieder.

### Die direkte Registrierung überspringen (Setup-Version)

Pro Client (Claude Code `~/.claude.json`, Codex `~/.codex/config.toml`) überspringt Setup die direkte Registrierung nur dann, wenn das Toolport-Gateway registriert ist und existiert und die Toolport-Registry in den Profilen dieses Gateways einen aktivierten Server hat, dessen `command`-Dateiname (ohne Beachtung der Groß-/Kleinschreibung, ohne `.exe`) `plumivox` lautet und der mit `--stdio` startet. Lässt sich das nicht feststellen, registriert Setup direkt. Setup fügt Clients, die Sie entfernt haben, oder Server, die Sie in Toolport deaktiviert haben, nie wieder hinzu und entfernt auch nie direkte Registrierungen: Wenn Sie Toolport erst später hinzugefügt haben, entfernen Sie sie mit `codex mcp remove plumivox` und `claude mcp remove plumivox --scope user`.

Startet dieser Toolport-Server eine andere ausführbare Datei als die dieses Setups (ein altes Plugin-`dist`, eine Kopie und so weiter), überspringt Setup die direkte Registrierung trotzdem, warnt aber in der Startanleitung und in `app-update.log`. Richten Sie den Befehl auf `%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe`; die Warnung verschwindet beim nächsten Start. Bei Codex unterdrückt die direkte Registrierung den MCP des alten Plugins. Überspringt Setup sie und das alte Plugin ist noch aktiviert, kann Plumivox daher zweimal starten; deaktivieren oder entfernen Sie das Plugin.

Legen Sie `mcp_registration` in `app-update\app-update.json` im Datenordner fest:

| Wert | Verhalten |
|---|---|
| `auto` (Standard) | Überspringen, wenn Toolport Plumivox bereitstellt. |
| `direct` | Immer direkt registrieren. |
| `off` | Nie automatisch Registrierungen hinzufügen; die Deinstallation entfernt sie weiterhin. |

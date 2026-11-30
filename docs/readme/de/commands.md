# Befehlszeilenoptionen

Die Optionen von `plumivox.exe` (`plumivox` unter macOS). Ohne Optionen zeigt der Start der Setup-Installation in einem Terminal die Einstiegsanleitung; andernfalls läuft der stdio-MCP-Server.

| Option | Zweck |
| --- | --- |
| `--stdio` | Den stdio-MCP-Server ausführen (von Claude Code und Codex verwendet) |
| `--setup [options]` | Ein X-Konto (Einstellungsname, Standardkonto, X-Benutzername) interaktiv registrieren |
| `--login [--account NAME]` | Chrome mit dem dedizierten Profil des Kontos öffnen, damit Sie sich von Hand bei X anmelden können (wartet, bis Sie das Fenster schließen; unter macOS, bis Sie Chrome mit Cmd+Q beenden) |
| `--post-guard status` oder `clear [--account NAME \| --user NAME]` | Die Posting-Pause prüfen und aufheben |
| `--rejection-log on [--days N] \| off \| status \| show \| clear` | Zeitlich begrenztes lokales Protokoll geschwärzter X-Ablehnungstexte (standardmäßig aus) |
| `--update-apply` | Ein heruntergeladenes Update anwenden, wenn kein anderer Plumivox-Prozess läuft (wird bei der Anmeldung ausgeführt) |
| `--uninstall-setup [--apply]` | Die Registrierungen der Setup-Installation entfernen (zuerst den Plan prüfen, dann `--apply` hinzufügen) |
| `--version` | Die Version anzeigen |
| `--help` | Die Verwendung in Ihrer Sprache anzeigen |

Optionen von `--setup`:

| Option | Zweck |
| --- | --- |
| `--check` | Die Einstellungen, den Profilordner und den Chrome-Speicherort lokal prüfen. Chrome wird nicht gestartet, und es gibt keinen Netzwerkzugriff |
| `--login` / `--no-login` | Sich direkt nach dem Hinzufügen des Kontos anmelden oder nur zeigen, wie es geht (Standard: nachfragen) |
| `--settings-path <path>` | Diese Einstellungsdatei verwenden (ein absoluter Pfad ohne Links; der Installationsordner von Setup wird abgelehnt) |
| `--account <name>` | Hinzuzufügender Einstellungsname (Standard `main`) |
| `--default-account <name>` | Beim Hinzufügen zu speicherndes Standardkonto |
| `--set-default-account <name>` | Nur das Standardkonto ändern |

Exit-Codes: `--login` gibt 0 (als der konfigurierte Benutzer angemeldet), 1 (fehlgeschlagen oder nicht angemeldet), 2 (ungültige Argumente) oder 3 (ein anderes Konto oder nicht überprüfbar) zurück. `--post-guard clear` braucht ein interaktives Terminal, in dem Sie den angezeigten Namen (oder `all`) eingeben: 0 Erfolg, 1 Speicherfehler oder ein Post in Bearbeitung, 2 ungültige Argumente, kein Terminal oder abweichende Eingabe. Eine Einstellung, deren Name den X-Benutzernamen enthält, wird als `<user>` gespeichert und muss mit `--user` aufgehoben werden. `plumivox --post-guard`, `--rejection-log` und der MCP-Server müssen `PLUMIVOX_STATE_DIR` gemeinsam nutzen. Die Anzeigesprache folgt `PLUMIVOX_LANGUAGE` und dann Ihrem Betriebssystem (neun Sprachen; der Text der MCP-Tools bleibt Englisch).

Plumivox hat die Optionen des verwalteten Proxys (`--proxy-daemon`, `--relay-log`, `--prepare-key`, `--private-key-path`, `--api-key`) nicht mehr; sie werden als unbekannte Argumente abgelehnt.

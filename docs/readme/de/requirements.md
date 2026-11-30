# Voraussetzungen

- Windows x64 oder ein Mac mit Apple Silicon (macOS ARM64). Der MCP-Server selbst ist eine native, in Rust geschriebene ausführbare Datei, sodass Sie weder Node.js noch Rust installieren müssen.
- Google Chrome. Es ist der einzige unterstützte Browser (ohne ihn schlagen Aufrufe mit `BROWSER_UNAVAILABLE` fehl). Plumivox verwendet für jedes Konto einen eigenen Ordner (ein dediziertes Profil), sodass Ihre alltäglichen Chrome-Anmeldungen und Erweiterungen nie angetastet werden.
- Claude Code oder Codex als MCP-Client.
- Ein X-Konto, bei dem Sie sich anmelden können. Die Anmeldung nehmen Sie selbst vor, in einem Chrome-Fenster, das Plumivox mit `plumivox --login` öffnet.
- Die Ersteinrichtung unter Windows und macOS verwendet die mitgelieferte ausführbare Datei. PowerShell 7 (`pwsh`) ist nicht erforderlich.

Plumivox benötigt, speichert oder verlangt weder Ihr X-Passwort noch Bestätigungscodes oder Cookies, und es braucht auch keinen API-Schlüssel, keinen Drittanbieter-API-Vertrag, keinen Server und keinen Proxy. Lesen und Posten laufen in einem Chrome im Hintergrund (ohne Fenster), der danach geschlossen wird.

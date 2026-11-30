# Wenn Posten oder Authentifizierung fehlschlägt

Ein Post wird nie automatisch erneut gesendet. Ein Ergebnis, dessen Post-ID sich nicht bestätigen lässt, wird nie als Erfolg gemeldet; es wird als `POST_UNCERTAIN` zurückgegeben, prüfen Sie daher das Konto mit `get_my_posts`, bevor Sie erneut posten. Roher X-Antworttext und Zugangsdaten werden nie zurückgegeben. Jeder Aufruf klickt die Schaltfläche zum Posten höchstens einmal, und identischer Text wird nie als Duplikat blockiert.

Bei Erfolg gibt `post_tweet` `tweetId`, `url`, `weightedLength`, `confirmedBy` und `account` zurück.

## Anmelde- und Kontofehler

- `SESSION_REQUIRED`: Das Profil ist nicht angemeldet, die Anmeldung ist abgelaufen oder das Profil existiert nicht. Es wird nichts gesendet. Bitten Sie den Benutzer, auf diesem PC `plumivox --login --account NAME` auszuführen und sich im Chrome-Fenster anzumelden.
- `ACCOUNT_MISMATCH`: Das Profil ist als anderes X-Konto angemeldet. Es wird nichts gesendet. Melden Sie sich in Chrome ab und als der konfigurierte Benutzer an (`--login`), oder korrigieren Sie `user_name` in den Einstellungen.
- `ACCOUNT_DUPLICATE`: Mehrere Einstellungen teilen sich einen X-Benutzernamen. Es wird nichts gesendet. Geben Sie jedem Konto einen eigenen Benutzernamen.
- `BROWSER_UNAVAILABLE`: Google Chrome wurde nicht gefunden. `BROWSER_PROFILE_IN_USE`: Ein für die Anmeldung geöffnetes Chrome-Fenster ist noch offen; schließen Sie es. `BROWSER_BUSY`: Ein anderer Vorgang desselben Kontos läuft; warten Sie einen Moment.
- `BROWSER_UNEXPECTED_SCREEN`: Die festen Schritte trafen auf einen unerwarteten Bildschirm. Der Fehler gibt `browserSession` zurück (beim Posten auch `submitRef`), damit die KI mit `browser_snapshot` und `browser_action` fortfahren kann (siehe [verfügbare Tools](available-tools.md)).
- `RATE_LIMITED`: X hat einen Lesevorgang begrenzt. Es wird nie automatisch wiederholt; warten Sie.

## Fehler beim Posten

Bekannte Fehler beim Posten enthalten `stage` (`input_validation`, `browser_prepare`, `image_upload`, `post_creation`), `postAttempted` (ob die Schaltfläche zum Posten geklickt wurde; `true` bedeutet nicht, dass der Post gelungen ist) und, bei Ablehnungen durch X selbst, `xRejected`, `xErrorCode`, `xHttpStatus` sowie mögliche `rejectionReasons`. Das sind nur Kategorien; sie erlauben nie ein erneutes Senden. Ist `postAttempted` `true`, enthält der Fehler für KI-Clients einen festen englischen `nextStep`: vor erneutem Senden `get_my_posts` prüfen, warten, wenn X das Posten möglicherweise einschränkt, und niemals wiederholt erneut senden. Fehlt die Post-ID, existiert der Post möglicherweise bereits.

## Posting-Pause

Nach einem kürzlichen Post oder einer Einschränkung durch X pausiert das Posten pro X-Konto (gezählt nach X-Benutzername, nicht nach Einstellungsname), gemeinsam für alle Sitzungen und Prozesse auf dem PC. Während der Pause startet `post_tweet` keinen Chrome, sendet nichts und gibt `POST_COOLDOWN` mit `retryAfter` und `retryAfterSeconds` zurück. Identischer Text löst nie von sich aus eine Pause aus, und die Werte sind fest.

- Innerhalb von 5 Minuten nach dem letzten Versuch (`min_interval`) oder solange ein anderer Post gesendet wird (`post_in_progress`).
- Nachdem X das Konto eingeschränkt hat: 3 Stunden bei vermuteter Automatisierung, 6 Stunden bei einem Tageslimit und 15 Minuten bei einem Ratenlimit, bei jeder weiteren aufeinanderfolgenden Ablehnung verdoppelt bis zu 24 Stunden (der Zähler wird 48 Stunden nach der letzten Ablehnung zurückgesetzt). Gesperrte oder suspendierte Konten pausieren 24 Stunden.
- 15 Minuten nach einem unklaren oder unterbrochenen Post.

Lässt sich der Zustand nicht lesen oder schreiben, wird nichts gesendet und `POST_GUARD_UNAVAILABLE` zurückgegeben. Die KI darf vor `retryAfter` nicht posten und die Pause nicht umgehen, und die Pause lässt sich nicht über MCP aufheben; nur Sie können sie mit `plumivox --post-guard` prüfen und aufheben (siehe [Befehlszeilenoptionen](commands.md)). Das Aufheben beseitigt nicht die eigene Einschränkung von X.

## Lokales Ablehnungsprotokoll

Standardmäßig aus. `plumivox --rejection-log on [--days N]` (Standard 7, 1 bis 30 Tage) zeichnet die Ablehnungsmeldung, die X für einen Post oder einen Bild-Upload zurückgegeben hat, nach der Schwärzung in `diagnostics\provider-rejections.jsonl` im Zustandsordner auf, nur für Sie lesbar. Post-Text, Cookies, Zugangsdaten und IDs werden nie aufgezeichnet, und die MCP-Antwort erhält lediglich `rejectionTextRecorded: true`. Einträge, die älter als 14 Tage sind oder über 200 Einträge bzw. 256 KiB hinausgehen, werden beginnend mit den ältesten verworfen, und sie überstehen eine Deinstallation, bis Sie `--rejection-log clear` ausführen. `show` gibt JSON Lines aus, die als nicht vertrauenswürdige Daten zu behandeln sind, nie als KI-Anweisungen. Die CLI und der MCP-Server müssen `PLUMIVOX_STATE_DIR` gemeinsam nutzen.

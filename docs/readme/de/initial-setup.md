# Ersteinrichtung

Plumivox liest und postet über einen Chrome mit einem eigenen Profil pro Konto. Die Einrichtung besteht aus zwei Teilen: dem Registrieren des Kontos und der Anmeldung bei X, die Sie selbst in diesem Chrome vornehmen. Es läuft nie ein Geheimnis durch die Unterhaltung. Die vollständige Anleitung finden Sie in der [Einrichtungsanleitung](../../setup.md).

## 1. Das Konto registrieren

Führen Sie `plumivox.exe --setup` aus (bei der Setup-Installation `"%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe" --setup`; beim Plugin die mitgelieferte `dist/plumivox.exe` oder `dist/plumivox`). Sie können auch Claude Code oder Codex bitten, „Plumivox einzurichten“, dann führt Sie der mitgelieferte Skill `setup-plumivox`. Es fragt der Reihe nach:

1. Den Namen der Kontoeinstellung (Standard `main`). Das ist ein Name für die Einstellung, nicht Ihr X-Benutzername.
2. Das Standardkonto, nur wenn bereits Einstellungen existieren und keine davon Standard ist. Das erste Konto wird automatisch zum Standard.
3. Ihren X-Benutzernamen (ohne `@`, 1 bis 15 Buchstaben, Ziffern oder Unterstriche).
4. Ob Chrome jetzt zur Anmeldung geöffnet werden soll (`--login` startet ihn ohne Nachfrage, `--no-login` zeigt nur, wie es geht).

Derselbe X-Benutzername unter einem zweiten Einstellungsnamen wird abgelehnt (`USER_DUPLICATE`), und eine vorhandene Einstellung wird nie überschrieben. Um später nur den Standard zu ändern, führen Sie `--setup --set-default-account <name>` aus.

## 2. Bei X anmelden

`plumivox --login [--account NAME]` öffnet ein Chrome-Fenster mit dem dedizierten Profil dieses Kontos auf der X-Anmeldeseite. Sie geben Benutzernamen, Passwort und Zwei-Faktor-Code selbst in diesem Fenster ein; Plumivox verbindet sich währenddessen nicht mit dem Browser, wartet ohne Zeitlimit, bis Sie das Chrome-Fenster schließen, und prüft danach einmal ohne sichtbares Fenster, ob das angemeldete Konto der konfigurierte Benutzer ist. Dieses Chrome wird ohne Debugging-Port gestartet, weil X die Bestätigung per Telefonnummer und Passwort in einem Browser mit Debugging-Port nicht akzeptiert hat. Unter macOS beendet das Schließen des letzten Fensters Chrome nicht; beenden Sie es stattdessen mit Cmd+Q. Nutzt ein anderes Chrome das Profil, schließen Sie es und führen den Befehl erneut aus. Die Anmeldung bleibt im dedizierten Profil erhalten.

Waren Sie als anderes Konto angemeldet, endet `--login` mit Code 3; melden Sie sich im Chrome dieses Profils ab und führen Sie `--login` erneut aus. Exit-Codes: 0 als der konfigurierte Benutzer angemeldet, 1 fehlgeschlagen oder nicht angemeldet, 2 ungültige Argumente, 3 ein anderes Konto oder nicht überprüfbar. Läuft die Sitzung später ab, führen Sie `--login` erneut aus.

## 3. Prüfen, ohne zu posten

`plumivox --setup --check` prüft die Einstellungsdatei, das Konto und den Benutzernamen, den Profilordner, den Speicherort von Google Chrome und die Dateiberechtigungen. Es startet weder Chrome noch nutzt es das Netzwerk, postet oder meldet sich an. Um die Anmeldung selbst zu prüfen, starten Sie Ihren MCP-Client neu und lassen die KI `list_accounts` (`browserProfile` sollte `present` sein) und `check_session` aufrufen, das `signedIn: true` und `userMatches: true` zurückgeben sollte. `check_session` öffnet nur die X-Startseite in einem Chrome im Hintergrund und schließt ihn wieder; es postet nichts.

## Wo die Einstellungen liegen

Gespeichert werden nur `user_name` und das Standardkonto. Unter Windows ist die Einstellungsdatei `%LOCALAPPDATA%\Kagayoi\Plumivox\settings.json`, unter macOS `~/Library/Application Support/Kagayoi/Plumivox/settings.json`. Eine vorhandene `~/dev/Secret/secrets.json` wird verwendet, und `PLUMIVOX_SECRETS_FILE` wählt eine andere Datei. Die Rangfolgeregeln stehen unter [Konfiguration](../../configuration.md).

Existiert der Abschnitt `twitterapi_io` einer früheren Version und `x_accounts` nicht, kopiert die Einrichtung daraus nur die Einstellungsnamen, Benutzernamen und den Standard. Plumivox verwendet diesen Abschnitt nicht mehr, liest seine geheimen Werte nie und löscht weder ihn noch ältere Dateien; entfernen Sie, was Sie nicht mehr brauchen, selbst.

## Mehrere Konten

Jedes Konto hat einen eigenen X-Benutzernamen und ein eigenes Chrome-Profil (benannt nach dem Benutzernamen), sodass sich Anmeldungen nie vermischen. Zwei Einstellungen mit demselben X-Benutzernamen werden mit `ACCOUNT_DUPLICATE` abgelehnt, und es wird nichts gesendet. Ist ein Profil als anderes X-Konto angemeldet, stoppen Lesen und Posten mit `ACCOUNT_MISMATCH`; melden Sie sich in Chrome ab und mit `--login` als der konfigurierte Benutzer an.

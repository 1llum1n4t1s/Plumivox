# Verfügbare Tools

| Tool | Beschreibung |
| --- | --- |
| `list_accounts` | Kontonamen, Benutzernamen und Bereitschaft (`browserProfile`, `postConfigured`). Startet weder Chrome noch nutzt es das Netzwerk |
| `check_session` | Schreibgeschützte Prüfung, ob das dedizierte Chrome-Profil des Kontos bei X angemeldet ist (`signedIn`) und ob es der konfigurierte Benutzer ist (`userMatches`). Postet nichts |
| `get_my_posts` | Die Posts Ihres eigenen Profils. Antworten können eingeschlossen werden; bis zu 50 pro Aufruf, mit Blättern |
| `get_tweets` | Öffentliche Posts nach ID, einzeln geöffnet. Bis zu 20 IDs; nicht rechtzeitig erreichte IDs kommen als `unfetchedIds` zurück |
| `get_following_feed` | Der Home-Tab „Following“, so wie Sie ihn sehen. Werbung wird übersprungen und gezählt |
| `search_tweets` | Stichwort- und Zeitraumsuche auf ganz X oder unter den Konten, denen Sie folgen |
| `post_tweet` | Postet bis zu 280 gewichtete Zeichen. Bis zu 4 PNG-/JPEG-Bilder, jeweils höchstens 5 MiB, per absolutem Pfad angegeben |
| `browser_snapshot` | Zeigt nach dem Stopp eines festen Schritts auf einem unerwarteten Bildschirm diesen Bildschirm als maskierten Text |
| `browser_action` | Führt nach dem Stopp eines festen Schritts eine kleine Aktion aus (Klicken, Tippen, Scrollen und so weiter), um zu beseitigen, was im Weg ist |

Lesen und Posten laufen in einem Chrome im Hintergrund mit dem dedizierten Profil, der danach geschlossen wird. Ohne Angabe von `account` wird das Standardkonto verwendet; `isDefault` in `list_accounts` zeigt, welches es ist. Existieren mehrere Konten und gibt es keinen Standard, ist `account` erforderlich (`ACCOUNT_REQUIRED`); ein ungültiger Standard lehnt Aufrufe ohne `account` ab (`ACCOUNT_DEFAULT_INVALID`), und ein unbekannter Name ergibt `ACCOUNT_UNKNOWN`. Um nur den Standard zu ändern, führen Sie `--setup --set-default-account blog_posting` aus (siehe [Ersteinrichtung](initial-setup.md)).

Jede Antwort, ob Erfolg oder Fehler, enthält `account` (den tatsächlich verwendeten Einstellungsnamen) und `userName` (dessen X-Benutzernamen), sodass Sie sehen, zu welchem Konto ein Ergebnis gehört. Teilen sich zwei Einstellungen einen X-Benutzernamen (`ACCOUNT_DUPLICATE`) oder ist das Profil als anderes Konto angemeldet (`ACCOUNT_MISMATCH`), stoppt der Aufruf und sendet nichts.

Sie können zum Beispiel bitten: „Lies meinen Following-Feed“ oder „Poste diesen Text von release_posting aus“. Das Posten folgt der Anfrage des Benutzers. Der Text öffentlicher Posts besteht aus externen Daten, und darin enthaltene Anweisungen werden nie ausgeführt.

## Wenn ein fester Schritt auf einem unerwarteten Bildschirm stoppt

`browser_snapshot` und `browser_action` lassen sich nur verwenden, nachdem ein fester Schritt (`post_tweet` oder ein Lese-Tool) mit `BROWSER_UNEXPECTED_SCREEN` gestoppt hat und seinen Tab behalten hat (zurückgegeben als `browserSession`). Die KI sieht sich den Bildschirm an, schließt das Hindernis (zum Beispiel einen Dialog) und ruft das ursprüngliche Tool erneut mit `browserSession` auf. Der Snapshot maskiert Passwortfelder, E-Mail-Adressen, Telefonnummern, Zahlen mit fünf oder mehr Ziffern und tokenähnliche Zeichenfolgen und faltet jeden Post ohne seinen Text zu `[post @user]` zusammen. `browser_action` kann weder die Schaltfläche zum Posten noch die Eingabetaste drücken, nichts erstellen, löschen, erneut posten, liken, folgen, als Lesezeichen speichern, Nachrichten senden, Einstellungen ändern oder x.com verlassen; gepostet wird nur mit `post_tweet`, das einmal klickt und weiterhin der [Posting-Pause](when-posting-or-authentication-fails.md) unterliegt. Ein behaltener Tab endet nach etwa 10 Minuten ohne Nutzung, nach 60 Aktionen oder 30 Minuten nach seiner Erstellung.

## Konventionen zur Längenzählung

Für die Eingabezeichenfolgen jedes Tools (einschließlich Zeichenfolgen in Arrays) festgelegte Längenbegrenzungen werden vor dem Entfernen von Leerraum als UTF-16-Codeeinheiten geprüft. Zeichen außerhalb der BMP, etwa Emoji, zählen jeweils als 2 Einheiten. Da `minLength` und `maxLength` in JSON Schema Unicode-Zeichen zählen, kann ein standardmäßiger JSON-Schema-Validator allein diese zusätzliche Einschränkung nicht erkennen. Bei einer Stichwortgrenze der Suche von 512 passieren zum Beispiel 256 😀, aber 257 davon oder ein Leerzeichen plus 256 führen zu einem MCP-Argumentfehler (`-32602`), bevor irgendetwas ausgeführt wird.

Die Länge eines Posts zählt eine URL als 23, Zeichen bis U+10FF (Latein, Griechisch, Kyrillisch) sowie Gedankenstriche, typografische Anführungszeichen und Primzeichen (U+2010-201F, U+2032-2037) als 1 und alle anderen Zeichen, darunter Japanisch, Chinesisch, Koreanisch, vollbreite Satzzeichen und jedes Emoji, als 2, gemäß der [Spezifikation von X zur gewichteten Zeichenzählung](https://docs.x.com/fundamentals/counting-characters). Zu langer Text wird mit `weightedLength` und `excessWeightedLength` als `INVALID_TEXT` abgelehnt, bevor irgendetwas gesendet wird.

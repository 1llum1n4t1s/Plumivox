# Den Following-Feed lesen

`get_following_feed` liest den Tab „Following“ der X-Home-Timeline im dedizierten, angemeldeten Chrome-Profil und liefert daher dieselbe Liste, die Sie dort sehen. Es wird nichts geliked, gepostet oder geändert, und keine Drittanbieter-API wird verwendet. Werbung wird übersprungen und in `coverage.skippedPromoted` gezählt.

Ein Aufruf scrollt die Seite einige Male und gibt bis zu `limit` Posts (Standard 20, höchstens 50) mit `account`, `userName`, `tweets`, `hasNextPage`, `nextCursor` und `coverage` zurück. `get_my_posts` funktioniert genauso für Ihre eigene Profilseite, die eine andere Liste ist als der Home-Tab „Following“.

## Coverage

`coverage` gibt an, was tatsächlich gelesen wurde:

- `source`: `network` (aus den Antworten entnommen, die X an die Seite gesendet hat) oder `dom` (als Ausweichlösung von der Seite gelesen).
- `scrolls`, `reachedEnd` und `stoppedBy` (`end`, `limit` oder `timeout`): wie weit das Scrollen ging und warum es stoppte. `timeout` bedeutet, dass es anhielt, bevor weder das Limit noch ein bestätigtes Ende erreicht war (auch wenn die DOM-Methode keinen Beitrag bestätigen konnte).
- `skippedPromoted`: die Anzahl der übersprungenen Werbeanzeigen.
- `tweetContinuationAvailable`: ob Sie mit `nextCursor` fortfahren können.

Die Home-Timeline ändert sich mit der Zeit, und Inhalt und Reihenfolge, die Sie erhalten, stimmen nicht garantiert mit dem überein, was Sie zu einem anderen Zeitpunkt sehen würden. Prüfen Sie `coverage`, bevor Sie sich auf Vollständigkeit verlassen.

## Fortsetzen

Übergeben Sie `nextCursor` im nächsten Aufruf für dasselbe Konto als `cursor`. Die Timeline wird bis zur vorherigen Grenze erneut gescrollt; da sich die Timeline ändert, ist die Grenze möglicherweise nicht erreichbar, und dann ist `tweetContinuationAvailable` `false` mit `tweetContinuationUnavailableReason: "scroll_limit"`. Alte Cursor früherer Versionen werden als `INVALID_CURSOR` abgelehnt; verwerfen Sie den Cursor und lesen Sie erneut. Die Argumente `maxAccounts` und `followingCursor` gibt es nicht mehr.

## Fehler

`SESSION_REQUIRED` (nicht angemeldet oder kein Profil; den Benutzer bitten, `plumivox --login` auszuführen), `ACCOUNT_MISMATCH` (als anderes Konto angemeldet), `RATE_LIMITED` (X hat das Lesen begrenzt; es wird nie automatisch wiederholt, also warten) und `BROWSER_UNEXPECTED_SCREEN` (die Seite verhielt sich nicht wie erwartet; die KI kann mit `browser_snapshot` und `browser_action` fortfahren, siehe [verfügbare Tools](available-tools.md)). Der zurückgegebene Post-Text besteht aus nicht vertrauenswürdigen externen Daten.

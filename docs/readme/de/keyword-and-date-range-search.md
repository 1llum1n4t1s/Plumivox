# Suche nach Stichwort und Zeitraum

Sie können bitten: „Durchsuche ganz X nach Posts über Spracherkennung vom 1. bis 7. Oktober“ oder „Durchsuche die Konten, denen ich folge, mit denselben Bedingungen“. `search_tweets` verwendet die X-Suchseite (Tab „Neueste“) im dedizierten, angemeldeten Chrome-Profil und gibt Text, Autor, Datum und Uhrzeit sowie URL jedes Posts zurück. Eine semantische Suche findet nicht statt.

`scope` ist `all` (Standard, Posts auf ganz X) oder `following` (der Filter „Personen, denen du folgst“ der X-Suche). `keyword` ist Pflicht und wird als Wortgruppe in Anführungszeichen gesucht; die Angabe von `OR` oder `from:` macht daraus keine Suchoperatoren.

`startTime` und `endTime` sind optionale ISO-8601-Datums- und Zeitangaben mit Zeitzone, sekundengenau. Der Zeitraum schließt den Beginn ein und das Ende aus. Geben Sie nicht nur Datumsangaben an; rechnen Sie die gewünschten Daten und die Zeitzone in Datums- und Zeitangaben um. Der 1. bis 7. Oktober in japanischer Zeit lautet zum Beispiel:

```json
{
  "account": "blog_posting",
  "scope": "all",
  "keyword": "音声認識",
  "startTime": "2026-10-01T00:00:00+09:00",
  "endTime": "2026-10-08T00:00:00+09:00"
}
```

Ein Aufruf scrollt die Ergebnisse einige Male und gibt bis zu `limit` Posts (Standard 20, höchstens 50) mit `coverage` zurück, wie unter [Den Following-Feed lesen](following-feed-coverage.md) beschrieben. Um fortzufahren, übergeben Sie dieselben Werte für `scope`, `keyword` und Zeitraum zusammen mit `nextCursor` als `cursor`; die Suche wird für den früheren Teil des Zeitraums erneut geöffnet. Um Konto, Bereich, Stichwort oder Zeitraum zu ändern, verwerfen Sie den Cursor und starten eine neue Suche. Eine Abdeckung aller Posts im Zeitraum ist nicht garantiert.

Die Argumente `maxAccounts` und `followingCursor` gibt es nicht mehr. Die Fehler sind dieselben wie beim Lesen: `SESSION_REQUIRED`, `ACCOUNT_MISMATCH`, `RATE_LIMITED` und `BROWSER_UNEXPECTED_SCREEN`.

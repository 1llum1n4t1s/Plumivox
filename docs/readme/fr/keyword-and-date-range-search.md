# Recherche par mot-clé et par période

Vous pouvez demander « recherche sur tout X les publications sur la reconnaissance vocale du 1er au 7 octobre » ou « recherche parmi les comptes que je suis avec les mêmes conditions ». `search_tweets` utilise la page de recherche de X (onglet des plus récents) dans le profil Chrome dédié et connecté et renvoie le texte, l'auteur, la date et l'heure et l'URL de chaque publication. Aucune recherche sémantique n'est effectuée.

`scope` vaut `all` (par défaut, publications sur tout X) ou `following` (le filtre « personnes que vous suivez » de la recherche X). `keyword` est obligatoire et est recherché comme une expression entre guillemets ; inclure `OR` ou `from:` n'en fait pas des opérateurs de recherche.

`startTime` et `endTime` sont facultatifs et sont des date-heures ISO 8601 avec fuseau horaire, à la seconde près. La période inclut le début et exclut la fin. Ne spécifiez pas des dates seules ; convertissez les dates et le fuseau horaire demandés en date-heures. Par exemple, du 1er au 7 octobre à l'heure du Japon :

```json
{
  "account": "blog_posting",
  "scope": "all",
  "keyword": "音声認識",
  "startTime": "2026-10-01T00:00:00+09:00",
  "endTime": "2026-10-08T00:00:00+09:00"
}
```

Un appel fait défiler les résultats quelques fois et renvoie jusqu'à `limit` publications (20 par défaut, 50 au maximum) avec `coverage`, comme décrit dans [lecture du fil « Abonnements »](following-feed-coverage.md). Pour continuer, passez les mêmes `scope`, `keyword` et période avec `nextCursor` comme `cursor` ; la recherche est rouverte pour la partie antérieure de la période. Pour changer de compte, de portée, de mot-clé ou de période, abandonnez le curseur et lancez une nouvelle recherche. La couverture de toutes les publications de la période n'est pas garantie.

Les arguments `maxAccounts` et `followingCursor` n'existent plus. Les erreurs sont les mêmes que pour la lecture : `SESSION_REQUIRED`, `ACCOUNT_MISMATCH`, `RATE_LIMITED` et `BROWSER_UNEXPECTED_SCREEN`.

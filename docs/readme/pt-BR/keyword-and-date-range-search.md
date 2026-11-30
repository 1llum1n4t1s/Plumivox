# Pesquisa por palavra-chave e intervalo de datas

Você pode pedir «pesquise em todo o X publicações sobre reconhecimento de voz de 1 a 7 de outubro» ou «pesquise nas contas que sigo com as mesmas condições». `search_tweets` usa a página de pesquisa do X (aba mais recentes) no perfil dedicado do Chrome com login feito e retorna o texto, o autor, a data e a hora e a URL de cada publicação. Nenhuma pesquisa semântica é realizada.

`scope` é `all` (padrão, publicações em todo o X) ou `following` (o filtro «pessoas que você segue» da pesquisa do X). `keyword` é obrigatório e é pesquisado como uma frase entre aspas; incluir `OR` ou `from:` não os transforma em operadores de pesquisa.

`startTime` e `endTime` são opcionais e são data e hora ISO 8601 com fuso horário, com precisão de segundos. O período inclui o início e exclui o fim. Não especifique apenas datas; converta as datas e o fuso horário solicitados em data e hora. Por exemplo, de 1 a 7 de outubro no horário do Japão:

```json
{
  "account": "blog_posting",
  "scope": "all",
  "keyword": "音声認識",
  "startTime": "2026-10-01T00:00:00+09:00",
  "endTime": "2026-10-08T00:00:00+09:00"
}
```

Uma chamada rola os resultados algumas vezes e retorna até `limit` publicações (padrão 20, no máximo 50) com `coverage`, conforme descrito em [leitura do feed de Seguindo](following-feed-coverage.md). Para continuar, passe o mesmo `scope`, `keyword` e período junto com `nextCursor` como `cursor`; a pesquisa é reaberta para a parte anterior do período. Para alterar a conta, o escopo, a palavra-chave ou o período, descarte o cursor e inicie uma nova pesquisa. A cobertura de todas as publicações do período não é garantida.

Os argumentos `maxAccounts` e `followingCursor` não existem mais. Os erros são os mesmos da leitura: `SESSION_REQUIRED`, `ACCOUNT_MISMATCH`, `RATE_LIMITED` e `BROWSER_UNEXPECTED_SCREEN`.

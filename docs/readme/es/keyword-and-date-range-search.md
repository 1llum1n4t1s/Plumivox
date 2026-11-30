# Búsqueda por palabra clave y rango de fechas

Puedes pedir «busca en todo X publicaciones sobre reconocimiento de voz del 1 al 7 de octubre» o «busca en las cuentas que sigo con las mismas condiciones». `search_tweets` usa la página de búsqueda de X (pestaña de lo más reciente) en el perfil dedicado de Chrome con la sesión iniciada y devuelve el texto, el autor, la fecha y la hora y la URL de cada publicación. No se realiza búsqueda semántica.

`scope` es `all` (predeterminado, publicaciones de todo X) o `following` (el filtro «personas a las que sigues» de la búsqueda de X). `keyword` es obligatorio y se busca como una frase entre comillas; incluir `OR` o `from:` no hace que funcionen como operadores de búsqueda.

`startTime` y `endTime` son opcionales y son fecha y hora ISO 8601 con zona horaria, con precisión de segundos. El periodo incluye el inicio y excluye el fin. No especifiques solo fechas; convierte las fechas y la zona horaria solicitadas en fecha y hora. Por ejemplo, del 1 al 7 de octubre en hora de Japón es:

```json
{
  "account": "blog_posting",
  "scope": "all",
  "keyword": "音声認識",
  "startTime": "2026-10-01T00:00:00+09:00",
  "endTime": "2026-10-08T00:00:00+09:00"
}
```

Una llamada desplaza los resultados unas cuantas veces y devuelve hasta `limit` publicaciones (por defecto 20, como máximo 50) con `coverage`, como se describe en [lectura del feed de Siguiendo](following-feed-coverage.md). Para continuar, pasa el mismo `scope`, `keyword` y periodo junto con `nextCursor` como `cursor`; la búsqueda se vuelve a abrir para la parte anterior del periodo. Para cambiar la cuenta, el ámbito, la palabra clave o el periodo, descarta el cursor y empieza una búsqueda nueva. No se garantiza la cobertura de todas las publicaciones del periodo.

Los argumentos `maxAccounts` y `followingCursor` ya no existen. Los errores son los mismos que en la lectura: `SESSION_REQUIRED`, `ACCOUNT_MISMATCH`, `RATE_LIMITED` y `BROWSER_UNEXPECTED_SCREEN`.

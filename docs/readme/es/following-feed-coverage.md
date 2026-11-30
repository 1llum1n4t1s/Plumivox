# Lectura del feed de Siguiendo

`get_following_feed` lee la pestaña «Siguiendo» de la cronología de inicio de X en el perfil dedicado de Chrome con la sesión iniciada, por lo que devuelve la misma lista que ves allí. No se da «me gusta», no se publica ni se cambia nada, y no se usa ninguna API de terceros. Los anuncios se omiten y se cuentan en `coverage.skippedPromoted`.

Una llamada desplaza la página unas cuantas veces y devuelve hasta `limit` publicaciones (por defecto 20, como máximo 50) con `account`, `userName`, `tweets`, `hasNextPage`, `nextCursor` y `coverage`. `get_my_posts` funciona igual para la página de tu propio perfil, que es una lista distinta de la pestaña Siguiendo de la página de inicio.

## Cobertura

`coverage` informa de lo que realmente se leyó:

- `source`: `network` (tomado de las respuestas que X envió a la página) o `dom` (leído de la página como alternativa).
- `scrolls`, `reachedEnd` y `stoppedBy` (`end`, `limit` o `timeout`): hasta dónde llegó el desplazamiento y por qué se detuvo. `timeout` significa que se detuvo sin llegar ni al límite ni a un final confirmado (incluido el caso en que el método DOM no pudo confirmar ninguna publicación).
- `skippedPromoted`: el número de anuncios omitidos.
- `tweetContinuationAvailable`: si puedes continuar con `nextCursor`.

La cronología de inicio cambia con el tiempo, y no se garantiza que el contenido y el orden que obtienes coincidan con lo que verías en otro momento. Comprueba `coverage` antes de confiar en que esté completo.

## Continuar

Pasa `nextCursor` como `cursor` en la siguiente llamada para la misma cuenta. La cronología se desplaza de nuevo hasta el límite anterior; como la cronología cambia, puede que no se alcance ese límite, y entonces `tweetContinuationAvailable` es `false` con `tweetContinuationUnavailableReason: "scroll_limit"`. Los cursores antiguos de versiones anteriores se rechazan como `INVALID_CURSOR`; descarta el cursor y vuelve a leer. Los argumentos `maxAccounts` y `followingCursor` ya no existen.

## Errores

`SESSION_REQUIRED` (sin sesión iniciada o sin perfil; pide al usuario que ejecute `plumivox --login`), `ACCOUNT_MISMATCH` (sesión iniciada con otra cuenta), `RATE_LIMITED` (X limitó la frecuencia de la lectura; nunca se reintenta automáticamente, así que espera) y `BROWSER_UNEXPECTED_SCREEN` (la página no se comportó como se esperaba; la IA puede continuar con `browser_snapshot` y `browser_action`, consulta las [herramientas disponibles](available-tools.md)). El texto de las publicaciones devueltas son datos externos no confiables.

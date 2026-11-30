# Cuando falla la publicación o la autenticación

Una publicación nunca se reenvía automáticamente. Un resultado cuyo ID de publicación no se puede confirmar nunca se notifica como éxito; se devuelve como `POST_UNCERTAIN`, así que revisa la cuenta con `get_my_posts` antes de volver a publicar. Nunca se devuelven el texto bruto de las respuestas de X ni las credenciales. Cada llamada pulsa el botón de publicar como máximo una vez, y un texto idéntico nunca se bloquea por duplicado.

Si tiene éxito, `post_tweet` devuelve `tweetId`, `url`, `weightedLength`, `confirmedBy` y `account`.

## Errores de inicio de sesión y de cuenta

- `SESSION_REQUIRED`: el perfil no ha iniciado sesión, la sesión caducó o el perfil no existe. No se envía nada. Pide al usuario que ejecute `plumivox --login --account NAME` en este PC e inicie sesión en la ventana de Chrome.
- `ACCOUNT_MISMATCH`: el perfil ha iniciado sesión con una cuenta de X distinta. No se envía nada. Cierra sesión en Chrome e inicia sesión como el usuario configurado (`--login`), o corrige `user_name` en los ajustes.
- `ACCOUNT_DUPLICATE`: varios ajustes comparten un mismo nombre de usuario de X. No se envía nada. Da a cada cuenta su propio nombre de usuario.
- `BROWSER_UNAVAILABLE`: no se encontró Google Chrome. `BROWSER_PROFILE_IN_USE`: sigue abierta una ventana de Chrome abierta para iniciar sesión; ciérrala. `BROWSER_BUSY`: se está ejecutando otra operación de la misma cuenta; espera un momento.
- `BROWSER_UNEXPECTED_SCREEN`: los pasos fijos encontraron una pantalla inesperada. El error devuelve `browserSession` (y `submitRef` para publicar) para que la IA pueda continuar con `browser_snapshot` y `browser_action` (consulta las [herramientas disponibles](available-tools.md)).
- `RATE_LIMITED`: X limitó la frecuencia de una lectura. Nunca se reintenta automáticamente; espera.

## Errores de publicación

Los errores de publicación conocidos incluyen `stage` (`input_validation`, `browser_prepare`, `image_upload`, `post_creation`), `postAttempted` (si se pulsó el botón de publicar; `true` no significa que la publicación haya tenido éxito) y, para los rechazos hechos por el propio X, `xRejected`, `xErrorCode`, `xHttpStatus` y `rejectionReasons` candidatos. Son solo categorías; nunca permiten reenviar. Cuando `postAttempted` es `true`, el error incluye un `nextStep` fijo en inglés para los clientes de IA: revisar `get_my_posts` antes de volver a enviar, esperar si X puede estar restringiendo la publicación y no reenviar repetidamente. Si falta el ID de publicación, la publicación puede existir ya.

## Pausa de publicación

Tras una publicación reciente o una restricción de X, la publicación se pausa por cuenta de X (contada por nombre de usuario de X, no por nombre del ajuste), compartida por todas las sesiones y procesos del PC. Mientras está en pausa, `post_tweet` no inicia Chrome, no envía nada y devuelve `POST_COOLDOWN` con `retryAfter` y `retryAfterSeconds`. Un texto idéntico nunca provoca por sí mismo una pausa, y los valores son fijos.

- Dentro de los 5 minutos posteriores al último intento (`min_interval`), o mientras se está enviando otra publicación (`post_in_progress`).
- Después de que X restringiera la cuenta: 3 horas por sospecha de automatización, 6 horas por un límite diario y 15 minutos por un límite de frecuencia, duplicándose con cada rechazo consecutivo hasta 24 horas (el recuento se reinicia 48 horas después del último). Las cuentas bloqueadas o suspendidas se pausan 24 horas.
- 15 minutos después de una publicación incierta o interrumpida.

Si el estado no se puede leer o escribir, no se envía nada y se devuelve `POST_GUARD_UNAVAILABLE`. La IA no debe publicar antes de `retryAfter` ni eludir la pausa, y la pausa no puede levantarse mediante MCP; solo tú puedes comprobarla y levantarla con `plumivox --post-guard` (consulta los [comandos](commands.md)). Levantarla no elimina la restricción del propio X.

## Registro local de rechazos

Desactivado por defecto. `plumivox --rejection-log on [--days N]` (por defecto 7, de 1 a 30 días) registra el mensaje de rechazo que X devolvió para una publicación o una subida de imagen, tras censurarlo, en `diagnostics\provider-rejections.jsonl` dentro de la carpeta de estado, legible solo por ti. Nunca se registran el texto de la publicación, las cookies, las credenciales ni los ID, y la respuesta MCP solo añade `rejectionTextRecorded: true`. Los registros de más de 14 días, o que superen las 200 entradas o 256 KiB, se descartan empezando por los más antiguos, y sobreviven a la desinstalación hasta que ejecutes `--rejection-log clear`. `show` imprime JSON Lines que deben tratarse como datos no confiables, nunca como instrucciones para la IA. La CLI y el servidor MCP deben compartir `PLUMIVOX_STATE_DIR`.

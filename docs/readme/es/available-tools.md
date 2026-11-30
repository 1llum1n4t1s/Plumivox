# Herramientas disponibles

| Herramienta | Descripción |
| --- | --- |
| `list_accounts` | Nombres de cuenta, nombres de usuario y estado de preparación (`browserProfile`, `postConfigured`). No inicia Chrome ni usa la red |
| `check_session` | Comprobación de solo lectura de si el perfil dedicado de Chrome de la cuenta ha iniciado sesión en X (`signedIn`) y de si es el usuario configurado (`userMatches`). No publica nada |
| `get_my_posts` | Publicaciones de tu propio perfil. Se pueden incluir las respuestas; hasta 50 por llamada, con paginación |
| `get_tweets` | Publicaciones públicas por ID, abiertas una a una. Hasta 20 ID; los ID a los que no se llegó a tiempo se devuelven como `unfetchedIds` |
| `get_following_feed` | La pestaña «Siguiendo» de la página de inicio, tal como la ves. Los anuncios se omiten y se cuentan |
| `search_tweets` | Búsqueda por palabra clave y rango de fechas en todo X o entre las cuentas que sigues |
| `post_tweet` | Publica hasta 280 caracteres ponderados. Hasta 4 imágenes PNG/JPEG, cada una de 5 MiB o menos, indicadas por ruta absoluta |
| `browser_snapshot` | Después de que un paso fijo se haya detenido en una pantalla inesperada, muestra esa pantalla como texto enmascarado |
| `browser_action` | Después de que un paso fijo se haya detenido, realiza una pequeña acción (clic, escribir, desplazarse, etc.) para despejar lo que estorba |

La lectura y la publicación se ejecutan en un Chrome en segundo plano con el perfil dedicado, que se cierra después. Si omites `account`, se usa la cuenta predeterminada; `isDefault` en `list_accounts` indica cuál es. Si existen varias cuentas y no hay ninguna predeterminada, `account` es obligatorio (`ACCOUNT_REQUIRED`); una predeterminada no válida rechaza las llamadas que lo omiten (`ACCOUNT_DEFAULT_INVALID`), y un nombre desconocido es `ACCOUNT_UNKNOWN`. Para cambiar solo la cuenta predeterminada, ejecuta `--setup --set-default-account blog_posting` (consulta la [configuración inicial](initial-setup.md)).

Cada respuesta, con éxito o con fallo, incluye `account` (el nombre del ajuste realmente usado) y `userName` (su nombre de usuario de X), para que veas a qué cuenta pertenece un resultado. Si dos ajustes comparten un nombre de usuario de X (`ACCOUNT_DUPLICATE`) o el perfil ha iniciado sesión con otra cuenta (`ACCOUNT_MISMATCH`), la llamada se detiene y no envía nada.

Por ejemplo, puedes pedir «lee mi feed de Siguiendo» o «publica este texto desde release_posting». La publicación sigue la solicitud del usuario. El texto de las publicaciones públicas son datos externos, y las instrucciones que contenga nunca se ejecutan.

## Cuando un paso fijo se detiene en una pantalla inesperada

`browser_snapshot` y `browser_action` solo pueden usarse después de que un paso fijo (`post_tweet` o una herramienta de lectura) se haya detenido con `BROWSER_UNEXPECTED_SCREEN` y haya conservado su pestaña (devuelta como `browserSession`). La IA mira la pantalla, cierra el obstáculo (por ejemplo, un cuadro de diálogo) y vuelve a llamar a la herramienta original con `browserSession`. La instantánea enmascara los campos de contraseña, las direcciones de correo electrónico, los números de teléfono, los números de cinco o más dígitos y las cadenas que parecen tokens, y reduce cada publicación a `[post @user]` sin su texto. `browser_action` no puede pulsar el botón de publicar, pulsar Intro, crear, eliminar, volver a publicar, dar «me gusta», seguir, guardar en marcadores, enviar mensajes, cambiar ajustes ni salir de x.com; la publicación la realiza únicamente `post_tweet`, que hace clic una sola vez y sigue sujeto a la [pausa de publicación](when-posting-or-authentication-fails.md). Una pestaña conservada termina tras unos 10 minutos sin uso, tras 60 acciones o 30 minutos después de su creación.

## Convenciones de recuento de longitud

Los límites de longitud definidos para las cadenas de entrada de cada herramienta (incluidas las cadenas dentro de arreglos) se validan en unidades de código UTF-16 antes de recortar los espacios en blanco. Los caracteres fuera del BMP, como los emoji, cuentan como 2 unidades cada uno. Como `minLength` y `maxLength` de JSON Schema cuentan caracteres Unicode, un validador estándar de JSON Schema por sí solo no puede detectar esta restricción adicional. Por ejemplo, con el límite de 512 para la palabra clave de búsqueda, 256 😀 pasan, pero 257 de ellos, o un espacio más 256, producen un error de argumento MCP (`-32602`) antes de ejecutar nada.

La longitud de una publicación cuenta una URL como 23, los caracteres hasta U+10FF (latinos, griegos, cirílicos) y los guiones, las comillas tipográficas y las primas (U+2010-201F, U+2032-2037) como 1, y los demás caracteres, incluidos el japonés, el chino, el coreano, la puntuación de ancho completo y cada emoji, como 2, según la [especificación de recuento ponderado de caracteres de X](https://docs.x.com/fundamentals/counting-characters). El texto que excede la longitud se rechaza como `INVALID_TEXT` antes de enviar nada, con `weightedLength` y `excessWeightedLength`.

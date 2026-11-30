# Configuración inicial

Plumivox lee y publica mediante un Chrome que tiene un perfil dedicado para cada cuenta. La configuración tiene dos partes: registrar la cuenta e iniciar sesión tú mismo en X en ese Chrome. Ningún secreto pasa nunca por la conversación. Para el recorrido completo, consulta la [guía de configuración](../../setup.md).

## 1. Registrar la cuenta

Ejecuta `plumivox.exe --setup` (para la instalación con Setup, `"%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe" --setup`; para el plugin, el `dist/plumivox.exe` o `dist/plumivox` incluido). También puedes pedirle a Claude Code o Codex que «configure Plumivox» y la skill `setup-plumivox` incluida te guiará. Pregunta, por orden:

1. El nombre del ajuste de la cuenta (predeterminado `main`). Es un nombre para el ajuste, no tu nombre de usuario de X.
2. La cuenta predeterminada, solo cuando ya existen ajustes y ninguno es el predeterminado. La primera cuenta pasa a ser la predeterminada automáticamente.
3. Tu nombre de usuario de X (sin `@`, de 1 a 15 letras, dígitos o guiones bajos).
4. Si abrir Chrome ahora para iniciar sesión (`--login` lo inicia sin preguntar, `--no-login` solo muestra cómo).

El mismo nombre de usuario de X bajo un segundo nombre de ajuste se rechaza (`USER_DUPLICATE`), y un ajuste existente nunca se sobrescribe. Para cambiar solo la cuenta predeterminada más adelante, ejecuta `--setup --set-default-account <name>`.

## 2. Iniciar sesión en X

`plumivox --login [--account NAME]` abre una ventana de Chrome con el perfil dedicado de esa cuenta en la página de inicio de sesión de X. Introduces tú mismo el nombre de usuario, la contraseña y el código de dos factores en esa ventana; Plumivox no se conecta al navegador mientras lo haces, espera sin límite de tiempo a que cierres la ventana de Chrome y después comprueba una sola vez, sin ventana, que la cuenta con la sesión iniciada es el usuario configurado. Este Chrome se inicia sin puerto de depuración porque X no aceptó la verificación por teléfono y contraseña en un navegador con puerto de depuración. En macOS, cerrar la última ventana no termina Chrome, así que ciérralo con Cmd+Q. Si otro Chrome usa el perfil, ciérralo y vuelve a ejecutar el comando. La sesión se conserva en el perfil dedicado.

Si iniciaste sesión con otra cuenta, `--login` termina con el código 3; cierra sesión en el Chrome de ese perfil y vuelve a ejecutar `--login`. Códigos de salida: 0 sesión iniciada como el usuario configurado, 1 fallo o sin sesión iniciada, 2 argumentos no válidos, 3 una cuenta distinta o no se pudo verificar. Si la sesión caduca más tarde, vuelve a ejecutar `--login`.

## 3. Comprobar sin publicar

`plumivox --setup --check` comprueba el archivo de ajustes, la cuenta y el nombre de usuario, la carpeta del perfil, la ubicación de Google Chrome y los permisos de archivo. No inicia Chrome, no usa la red, no publica ni inicia sesión. Para comprobar el propio inicio de sesión, reinicia tu cliente MCP y pide a la IA que llame a `list_accounts` (`browserProfile` debería ser `present`) y a `check_session`, que debería devolver `signedIn: true` y `userMatches: true`. `check_session` solo abre la página de inicio de X en un Chrome en segundo plano y lo cierra; no publica nada.

## Dónde se guardan los ajustes

Solo se almacenan `user_name` y la cuenta predeterminada. En Windows, el archivo de ajustes es `%LOCALAPPDATA%\Kagayoi\Plumivox\settings.json`, y en macOS `~/Library/Application Support/Kagayoi/Plumivox/settings.json`. Si existe un `~/dev/Secret/secrets.json`, se usa, y `PLUMIVOX_SECRETS_FILE` selecciona otro archivo. Consulta la [configuración](../../configuration.md) para ver las reglas de precedencia.

Si existe la sección `twitterapi_io` de una versión anterior y no existe `x_accounts`, la configuración copia de ella solo los nombres de los ajustes, los nombres de usuario y el valor predeterminado. Plumivox ya no usa esa sección, nunca lee sus valores secretos y nunca la elimina ni elimina archivos anteriores; elimina tú mismo lo que ya no necesites.

## Varias cuentas

Cada cuenta tiene su propio nombre de usuario de X y su propio perfil de Chrome (con nombre derivado del nombre de usuario), de modo que las sesiones nunca se mezclan. Dos ajustes con el mismo nombre de usuario de X se rechazan con `ACCOUNT_DUPLICATE` y no se envía nada. Si un perfil ha iniciado sesión con otra cuenta de X, la lectura y la publicación se detienen con `ACCOUNT_MISMATCH`; cierra sesión en Chrome e inicia sesión como el usuario configurado con `--login`.

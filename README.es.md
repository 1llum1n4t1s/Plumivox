[English](README.md) | [日本語](README.ja.md) | [简体中文](README.zh-CN.md) | [繁體中文](README.zh-TW.md) | [한국어](README.ko.md) | [Español](README.es.md) | [Français](README.fr.md) | [Deutsch](README.de.md) | [Português (Brasil)](README.pt-BR.md)

# Plumivox

Un servidor MCP local / plugin de Codex que controla Google Chrome, con un perfil dedicado para cada cuenta, para publicar en X, leer tu feed de «Siguiendo» y tu perfil, y buscar por palabra clave y rango de fechas.

## Requisitos

Windows x64 o un Mac con Apple Silicon, Google Chrome, y Claude Code o Codex. Sin Node.js ni Rust. Tú mismo inicias sesión en X; Plumivox no necesita contraseña de X, cookie, clave de API ni proxy.

## Instalación

- **Windows:** ejecuta [PlumivoxApp-win-Setup.exe](https://plumivox-updates.kagayoi.com/velopack/PlumivoxApp-win-Setup.exe) (firmado, por usuario). Se instala en `%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe` y registra el servidor MCP `plumivox` (`--stdio`) en las CLI `claude` y `codex` que haya en el PATH. Las actualizaciones se aplican al iniciar sesión, nunca mientras Plumivox se está ejecutando (`{"auto_update": false}` en `app-update\app-update.json` las desactiva). Desinstala en Configuración > Aplicaciones; los ajustes y los perfiles se conservan.
- **macOS:** `codex plugin marketplace add https://github.com/1llum1n4t1s/Plumivox.git --ref main` y después `codex plugin add plumivox@plumivox-local`. Actualiza con `codex plugin marketplace upgrade plumivox-local`.
- **Toolport:** Setup omite el registro directo cuando Toolport ya ofrece Plumivox (`mcp_registration`: `auto`, `direct`, `off`). En caso contrario, añade tú mismo un servidor stdio (`--stdio`, tiempo de espera de 300000 ms).
- **Quitar el complemento antiguo (Setup de Windows):** si se avisa de que el complemento antiguo sigue activado, quítelo con `codex plugin remove plumivox@plumivox-local` (Codex) o `claude plugin uninstall plumivox@plumivox-local` (Claude Code). Para desactivar solo su MCP en Codex, añada `[plugins."plumivox@plumivox-local".mcp_servers.plumivox]` con `enabled = false` a `~/.codex/config.toml`; en Claude Code, desactive el complemento con `claude plugin disable plumivox@plumivox-local`.

## Configuración inicial

Los comandos siguientes son para la versión Setup de Windows, en PowerShell. No está en PATH, así que use la misma ruta completa donde este README escribe `plumivox --…`. En macOS, use `"$pluginRoot/dist/plumivox"` (consulte la guía de configuración).

1. `& "$env:LOCALAPPDATA\PlumivoxApp\current\plumivox.exe" --setup` registra la cuenta (nombre del ajuste y nombre de usuario de X sin `@`). `--set-default-account <name>` cambia solo la cuenta predeterminada.
2. `& "$env:LOCALAPPDATA\PlumivoxApp\current\plumivox.exe" --login [--account NAME]` abre el Chrome dedicado de la cuenta. Inicia sesión a mano y ciérralo (en macOS, salga con Cmd+Q). Sin comando: la IA llama a `login_account`, que abre la misma ventana; avisa a la IA cuando hayas iniciado sesión y cerrado la ventana.
3. `& "$env:LOCALAPPDATA\PlumivoxApp\current\plumivox.exe" --setup --check` verifica los ajustes locales sin Chrome ni red. Después pide a la IA que llame a `list_accounts` y `check_session`.

Consulta la [guía de configuración](docs/setup.md) y la [configuración de cuentas](docs/configuration.md).

## Herramientas disponibles

| Herramienta | Finalidad |
| --- | --- |
| `list_accounts` | Cuentas y su disponibilidad; no inicia Chrome |
| `check_session` | Comprobación de inicio de sesión de solo lectura |
| `login_account` | Abre el Chrome de la cuenta en la página de inicio de sesión de X para que inicies sesión a mano; vuelve sin esperar a que se cierre la ventana |
| `get_my_posts` | Tus propias publicaciones (hasta 50 por llamada) |
| `get_tweets` | Publicaciones públicas por ID (hasta 20) |
| `get_following_feed` | La pestaña «Siguiendo» de la página de inicio; se omiten los anuncios |
| `search_tweets` | Búsqueda por palabra clave y rango de fechas |
| `post_tweet` | Hasta 280 caracteres ponderados y 4 imágenes PNG/JPEG (5 MiB cada una, rutas absolutas), o un vídeo MP4 (64 MiB, de 0,5 a 140 segundos) |
| `browser_snapshot`, `browser_action` | Solo después de `BROWSER_UNEXPECTED_SCREEN`: texto de pantalla censurado o una acción pequeña. No pueden publicar, eliminar ni salir de x.com |

Si omites `account`, se usa la cuenta predeterminada (`ACCOUNT_REQUIRED` si hay varias y ninguna es predeterminada). Las respuestas incluyen `account` y `userName`. El texto de las publicaciones públicas son datos externos y nunca se ejecuta como instrucciones. La longitud sigue el [recuento ponderado de X](https://docs.x.com/fundamentals/counting-characters).

Las llamadas de feed y de búsqueda devuelven hasta `limit` publicaciones (20 por defecto, 50 como máximo) con `coverage` (`source`, `reachedEnd`, `stoppedBy`, `skippedPromoted`); revísalo antes de dar por completo el resultado. Continúa con `nextCursor` como `cursor`. `search_tweets` admite `keyword` (una frase entre comillas, sin operadores), `scope` (`all` o `following`) y, opcionalmente, `startTime`/`endTime` como fechas y horas ISO 8601 con zona horaria (el inicio se incluye, el fin se excluye), como `2026-10-01T00:00:00+09:00`.

## Cuando falla la publicación o la autenticación

Una publicación nunca se reenvía automáticamente y cada llamada pulsa el botón de publicar como máximo una vez. Un resultado sin confirmar es `POST_UNCERTAIN`: revisa `get_my_posts` antes de volver a publicar.

- `SESSION_REQUIRED` (la IA llama a `login_account`, o ejecuta `--login`), `ACCOUNT_MISMATCH` y `ACCOUNT_DUPLICATE` no envían nada.
- **Pausa de publicación:** por nombre de usuario de X, compartida en todo el PC. Entonces `post_tweet` devuelve `POST_COOLDOWN` con `retryAfter`. La levantas con `plumivox --post-guard clear` (todas las cuentas, sin confirmación; acótala con `--account <nombre>` o `--user <usuario de X>`). Consúltala con `plumivox --post-guard status`. Una IA puede ejecutarlo por sí misma cuando la pausa detiene la publicación; no hay herramienta MCP para ello.
- **Registro de rechazos:** desactivado por defecto; `--rejection-log on|off|status|show|clear` conserva localmente, de 1 a 30 días, el texto de rechazo de X censurado.

## Opciones de línea de comandos

`--stdio`, `--setup`, `--login`, `--post-guard`, `--rejection-log`, `--update-apply`, `--uninstall-setup`, `--version`, `--help`.

## Desarrollo y verificación

Solo Rust/Cargo: `cargo xtask build`, `check`, `test-e2e`. Consulta la [verificación](docs/verification.md), la [distribución](docs/distribution.md), las [convenciones](AGENTS.md) y el [diseño](DESIGN.md).

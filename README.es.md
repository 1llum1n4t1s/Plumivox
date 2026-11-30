[English](README.md) | [日本語](README.ja.md) | [简体中文](README.zh-CN.md) | [繁體中文](README.zh-TW.md) | [한국어](README.ko.md) | [Español](README.es.md) | [Français](README.fr.md) | [Deutsch](README.de.md) | [Português (Brasil)](README.pt-BR.md)

# Plumivox

Un servidor MCP local / plugin de Codex que controla Google Chrome, con un perfil dedicado para cada cuenta, para publicar en X, leer tu feed de Siguiendo y tu perfil, y buscar por palabra clave y rango de fechas.

## Requisitos

Windows x64 o un Mac con Apple Silicon, y Google Chrome (el único navegador compatible); no hace falta Node.js ni Rust. Tú mismo inicias sesión en X en Chrome. Plumivox no necesita contraseña de X, código de verificación, cookie, clave de API, servidor ni proxy. [Detalles](docs/readme/es/requirements.md)

## Instalación

En Windows, ejecuta [PlumivoxApp-win-Setup.exe](https://plumivox-updates.kagayoi.com/velopack/PlumivoxApp-win-Setup.exe) (firmado, por usuario). En macOS, instala el plugin de Codex desde `main` en GitHub. [Detalles](docs/readme/es/installation.md)

## Configuración inicial

Ejecuta `plumivox.exe --setup` para registrar la cuenta; después ejecuta `plumivox --login` e inicia sesión en X manualmente en la ventana de Chrome que se abre. `--setup --check` verifica los ajustes locales sin iniciar Chrome. Sigue la [guía de configuración](docs/setup.md). [Detalles](docs/readme/es/initial-setup.md)

## Herramientas disponibles

Nueve herramientas cubren las cuentas (`list_accounts`, `check_session`), la lectura (`get_my_posts`, `get_tweets`, `get_following_feed`, `search_tweets`), la publicación (`post_tweet`: hasta 280 caracteres ponderados y 4 imágenes) y dos herramientas que la IA solo puede usar después de que un paso fijo se haya detenido en una pantalla inesperada (`browser_snapshot`, `browser_action`; solo `post_tweet` pulsa el botón de publicar). Si omites `account`, se usa la cuenta predeterminada, y cada respuesta incluye `account` y `userName`. El texto de las publicaciones públicas son datos externos y sus instrucciones no se ejecutan. [Referencia de herramientas](docs/readme/es/available-tools.md)

## Lectura del feed de Siguiendo

`get_following_feed` lee la pestaña «Siguiendo» de la página de inicio; `coverage` informa de lo que se leyó. [Detalles](docs/readme/es/following-feed-coverage.md)

## Búsqueda por palabra clave y rango de fechas

`search_tweets` admite una frase y un periodo opcional en ISO 8601, en todo X o entre las cuentas que sigues. [Detalles](docs/readme/es/keyword-and-date-range-search.md)

## Cuando falla la publicación o la autenticación

Una publicación nunca se reenvía automáticamente. Un resultado poco claro se devuelve como `POST_UNCERTAIN`, así que revisa la cuenta antes de volver a publicar. Si el perfil no ha iniciado sesión (`SESSION_REQUIRED`) o ha iniciado sesión con otra cuenta (`ACCOUNT_MISMATCH`), no se envía nada. Nunca se devuelven el texto bruto de X ni las credenciales. [Detalles](docs/readme/es/when-posting-or-authentication-fails.md)

## Opciones de línea de comandos

`--stdio`, `--setup`, `--login`, `--post-guard`, `--rejection-log`, `--version`, `--update-apply` y `--uninstall-setup`. [Detalles](docs/readme/es/commands.md)

## Desarrollo y verificación

Rust/Cargo únicamente mediante `cargo xtask`. Consulta el [desarrollo](docs/readme/es/development-and-verification.md), la [verificación](docs/verification.md), las [convenciones](AGENTS.md) y el [diseño](DESIGN.md).

## Más documentación

- [Guía de configuración](docs/setup.md) y [configuración de cuentas](docs/configuration.md)
- [Artefactos de distribución](docs/distribution.md)

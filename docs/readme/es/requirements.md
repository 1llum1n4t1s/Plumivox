# Requisitos

- Windows x64 o un Mac con Apple Silicon (macOS ARM64). El propio servidor MCP es un ejecutable nativo escrito en Rust, por lo que no necesitas instalar Node.js ni Rust.
- Google Chrome. Es el único navegador compatible (sin él, las llamadas fallan con `BROWSER_UNAVAILABLE`). Plumivox usa una carpeta independiente (un perfil dedicado) para cada cuenta, de modo que nunca toca tus sesiones ni extensiones habituales de Chrome.
- Claude Code o Codex, como cliente MCP.
- Una cuenta de X en la que puedas iniciar sesión. Tú mismo inicias sesión, en una ventana de Chrome que Plumivox abre con `plumivox --login`.
- La configuración inicial en Windows y macOS usa el ejecutable incluido. No se requiere PowerShell 7 (`pwsh`).

Plumivox no necesita, no guarda ni solicita tu contraseña de X, códigos de verificación o cookies, ni una clave de API, un contrato con una API de terceros, un servidor o un proxy. La lectura y la publicación se ejecutan en un Chrome en segundo plano (sin ventana) que se cierra después.

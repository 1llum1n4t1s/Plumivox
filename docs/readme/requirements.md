# Requirements

- Windows x64 or an Apple Silicon Mac (macOS ARM64). The MCP server itself is a native executable written in Rust, so you do not need to install Node.js or Rust.
- Google Chrome. It is the only supported browser (without it, calls fail with `BROWSER_UNAVAILABLE`). Plumivox uses a separate folder (a dedicated profile) for each account, so your everyday Chrome sign-ins and extensions are never touched.
- Claude Code or Codex, as the MCP client.
- An X account that you can sign in to. You sign in yourself, in a Chrome window that Plumivox opens with `plumivox --login`.
- Initial setup on Windows and macOS uses the bundled executable. PowerShell 7 (`pwsh`) is not required.

Plumivox does not need, hold, or ask for your X password, verification codes, or cookies, nor an API key, a third-party API contract, a server, or a proxy. Reading and posting run in a background Chrome (no window) that is closed afterwards.

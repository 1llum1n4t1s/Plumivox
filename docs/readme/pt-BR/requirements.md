# Requisitos

- Windows x64 ou um Mac com Apple Silicon (macOS ARM64). O próprio servidor MCP é um executável nativo escrito em Rust, então você não precisa instalar Node.js nem Rust.
- Google Chrome. É o único navegador compatível (sem ele, as chamadas falham com `BROWSER_UNAVAILABLE`). O Plumivox usa uma pasta separada (um perfil dedicado) para cada conta, de modo que seus logins e extensões habituais do Chrome nunca são tocados.
- Claude Code ou Codex, como cliente MCP.
- Uma conta do X na qual você consiga fazer login. Você mesmo faz o login, em uma janela do Chrome que o Plumivox abre com `plumivox --login`.
- A configuração inicial no Windows e no macOS usa o executável incluído. O PowerShell 7 (`pwsh`) não é necessário.

O Plumivox não precisa, não guarda nem pede a sua senha do X, códigos de verificação ou cookies, nem uma chave de API, um contrato de API de terceiros, um servidor ou um proxy. A leitura e a publicação rodam em um Chrome em segundo plano (sem janela), que é fechado depois.

[English](README.md) | [日本語](README.ja.md) | [简体中文](README.zh-CN.md) | [繁體中文](README.zh-TW.md) | [한국어](README.ko.md) | [Español](README.es.md) | [Français](README.fr.md) | [Deutsch](README.de.md) | [Português (Brasil)](README.pt-BR.md)

# Plumivox

Um servidor MCP local / plugin do Codex que controla o Google Chrome, com um perfil dedicado para cada conta, para publicar no X, ler seu feed de «Seguindo» e seu perfil, e pesquisar por palavra-chave e intervalo de datas.

## Requisitos

Windows x64 ou um Mac com Apple Silicon, Google Chrome, e Claude Code ou Codex. Sem Node.js nem Rust. Você mesmo faz login no X; o Plumivox não precisa de senha do X, cookie, chave de API nem proxy.

## Instalação

- **Windows:** execute o [PlumivoxApp-win-Setup.exe](https://plumivox-updates.kagayoi.com/velopack/PlumivoxApp-win-Setup.exe) (assinado, por usuário). Ele é instalado em `%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe` e registra o servidor MCP `plumivox` (`--stdio`) nas CLIs `claude` e `codex` que estiverem no PATH. As atualizações são aplicadas no logon, nunca enquanto o Plumivox está em execução (`{"auto_update": false}` em `app-update\app-update.json` as desativa). Desinstale em Configurações > Aplicativos; as configurações e os perfis são mantidos.
- **macOS:** `codex plugin marketplace add https://github.com/1llum1n4t1s/Plumivox.git --ref main` e depois `codex plugin add plumivox@plumivox-local`. Atualize com `codex plugin marketplace upgrade plumivox-local`.
- **Toolport:** o Setup pula o registro direto quando o Toolport já fornece o Plumivox (`mcp_registration`: `auto`, `direct`, `off`). Caso contrário, adicione você mesmo um servidor stdio (`--stdio`, tempo limite de 300000 ms).
- **Remover o plugin antigo (Setup do Windows):** se houver o aviso de que o plugin antigo continua ativado, remova-o com `codex plugin remove plumivox@plumivox-local` (Codex) ou `claude plugin uninstall plumivox@plumivox-local` (Claude Code). Para desativar só o MCP dele no Codex, adicione `[plugins."plumivox@plumivox-local".mcp_servers.plumivox]` com `enabled = false` a `~/.codex/config.toml`; no Claude Code, desative o plugin com `claude plugin disable plumivox@plumivox-local`.

## Configuração inicial

Os comandos abaixo são da versão Setup para Windows, no PowerShell. Ela não está no PATH; use o mesmo caminho completo onde este README escreve `plumivox --…`. No macOS, use `"$pluginRoot/dist/plumivox"` (veja o guia de configuração).

1. `& "$env:LOCALAPPDATA\PlumivoxApp\current\plumivox.exe" --setup` registra a conta (nome da configuração e nome de usuário do X sem `@`). `--set-default-account <name>` altera somente a conta padrão.
2. `& "$env:LOCALAPPDATA\PlumivoxApp\current\plumivox.exe" --login [--account NAME]` abre o Chrome dedicado da conta. Faça login manualmente e depois feche-o (no macOS, encerre com Cmd+Q). Sem comando: a IA chama `login_account`, que abre a mesma janela; avise a IA quando tiver feito login e fechado a janela.
3. `& "$env:LOCALAPPDATA\PlumivoxApp\current\plumivox.exe" --setup --check` verifica as configurações locais sem Chrome nem rede. Depois peça à IA que chame `list_accounts` e `check_session`.

Veja o [guia de configuração](docs/setup.md) e a [configuração de contas](docs/configuration.md).

## Ferramentas disponíveis

| Ferramenta | Finalidade |
| --- | --- |
| `list_accounts` | Contas e prontidão; não inicia o Chrome |
| `check_session` | Verificação de login somente leitura |
| `login_account` | Abre o Chrome da conta na página de login do X para você entrar manualmente; retorna sem esperar o fechamento da janela |
| `get_my_posts` | Suas próprias publicações (até 50 por chamada) |
| `get_tweets` | Publicações públicas por ID (até 20) |
| `get_following_feed` | A aba «Seguindo» da página inicial; os anúncios são ignorados |
| `search_tweets` | Pesquisa por palavra-chave e intervalo de datas |
| `post_tweet` | Até 280 caracteres ponderados e 4 imagens PNG/JPEG (5 MiB cada, caminhos absolutos), ou um vídeo MP4 (64 MiB, de 0,5 a 140 segundos) |
| `browser_snapshot`, `browser_action` | Somente após `BROWSER_UNEXPECTED_SCREEN`: texto de tela com dados ocultados ou uma pequena ação. Não podem publicar, excluir nem sair de x.com |

Se você omitir `account`, a conta padrão é usada (`ACCOUNT_REQUIRED` se houver várias e nenhuma for padrão). As respostas trazem `account` e `userName`. O texto das publicações públicas é dado externo e nunca é executado como instruções. O tamanho segue a [contagem ponderada do X](https://docs.x.com/fundamentals/counting-characters).

As chamadas de feed e de pesquisa retornam até `limit` publicações (padrão 20, máximo 50) com `coverage` (`source`, `reachedEnd`, `stoppedBy`, `skippedPromoted`); verifique-o antes de presumir que o resultado está completo. Continue com `nextCursor` como `cursor`. `search_tweets` aceita `keyword` (uma frase entre aspas, sem operadores), `scope` (`all` ou `following`) e, opcionalmente, `startTime`/`endTime` como data e hora ISO 8601 com fuso horário (o início é incluído, o fim é excluído), como `2026-10-01T00:00:00+09:00`.

## Quando a publicação ou a autenticação falha

Uma publicação nunca é reenviada automaticamente e cada chamada clica no botão de publicar no máximo uma vez. Um resultado não confirmado é `POST_UNCERTAIN`: verifique `get_my_posts` antes de publicar de novo.

- `SESSION_REQUIRED` (a IA chama `login_account`, ou execute `--login`), `ACCOUNT_MISMATCH` e `ACCOUNT_DUPLICATE` não enviam nada.
- **Pausa de publicação:** por nome de usuário do X, compartilhada em todo o PC. Então `post_tweet` retorna `POST_COOLDOWN` com `retryAfter`. Você a remove com `plumivox --post-guard clear` (todas as contas, sem confirmação; restrinja com `--account <nome>` ou `--user <usuário do X>`). Consulte com `plumivox --post-guard status`. Uma IA pode executá-lo por conta própria quando a pausa impedir a publicação; não há ferramenta MCP para isso.
- **Registro de rejeições:** desativado por padrão; `--rejection-log on|off|status|show|clear` mantém localmente, por 1 a 30 dias, o texto de rejeição do X com dados ocultados.

## Opções de linha de comando

`--stdio`, `--setup`, `--login`, `--post-guard`, `--rejection-log`, `--update-apply`, `--uninstall-setup`, `--version`, `--help`.

## Desenvolvimento e verificação

Somente Rust/Cargo: `cargo xtask build`, `check`, `test-e2e`. Veja a [verificação](docs/verification.md), a [distribuição](docs/distribution.md), as [convenções](AGENTS.md) e o [design](DESIGN.md).

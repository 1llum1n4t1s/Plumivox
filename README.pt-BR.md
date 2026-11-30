[English](README.md) | [日本語](README.ja.md) | [简体中文](README.zh-CN.md) | [繁體中文](README.zh-TW.md) | [한국어](README.ko.md) | [Español](README.es.md) | [Français](README.fr.md) | [Deutsch](README.de.md) | [Português (Brasil)](README.pt-BR.md)

# Plumivox

Um servidor MCP local / plugin do Codex que controla o Google Chrome, com um perfil dedicado para cada conta, para publicar no X, ler o seu feed de Seguindo e o seu perfil, e pesquisar por palavra-chave e intervalo de datas.

## Requisitos

Windows x64 ou um Mac com Apple Silicon, e Google Chrome (o único navegador compatível); não é preciso Node.js nem Rust. Você mesmo faz login no X no Chrome. O Plumivox não precisa de senha do X, código de verificação, cookie, chave de API, servidor nem proxy. [Detalhes](docs/readme/pt-BR/requirements.md)

## Instalação

No Windows, execute o [PlumivoxApp-win-Setup.exe](https://plumivox-updates.kagayoi.com/velopack/PlumivoxApp-win-Setup.exe) (assinado, por usuário). No macOS, instale o plugin do Codex a partir do `main` no GitHub. [Detalhes](docs/readme/pt-BR/installation.md)

## Configuração inicial

Execute `plumivox.exe --setup` para registrar a conta, depois execute `plumivox --login` e faça login no X manualmente na janela do Chrome que se abre. `--setup --check` verifica as configurações locais sem iniciar o Chrome. Siga o [guia de configuração](docs/setup.md). [Detalhes](docs/readme/pt-BR/initial-setup.md)

## Ferramentas disponíveis

Nove ferramentas cobrem contas (`list_accounts`, `check_session`), leitura (`get_my_posts`, `get_tweets`, `get_following_feed`, `search_tweets`), publicação (`post_tweet`: até 280 caracteres ponderados e 4 imagens) e duas ferramentas que a IA só pode usar depois que uma etapa fixa parou em uma tela inesperada (`browser_snapshot`, `browser_action`; somente `post_tweet` pressiona o botão de publicar). Se você omitir `account`, a conta padrão é usada, e toda resposta traz `account` e `userName`. O texto das publicações públicas é dado externo e as instruções contidas nele não são executadas. [Referência das ferramentas](docs/readme/pt-BR/available-tools.md)

## Leitura do feed de Seguindo

`get_following_feed` lê a aba «Seguindo» da página inicial; `coverage` informa o que foi lido. [Detalhes](docs/readme/pt-BR/following-feed-coverage.md)

## Pesquisa por palavra-chave e intervalo de datas

`search_tweets` aceita uma frase e um período opcional em ISO 8601, em todo o X ou entre as contas que você segue. [Detalhes](docs/readme/pt-BR/keyword-and-date-range-search.md)

## Quando a publicação ou a autenticação falha

Uma publicação nunca é reenviada automaticamente. Um resultado incerto é retornado como `POST_UNCERTAIN`, então verifique a conta antes de publicar de novo. Se o perfil não estiver logado (`SESSION_REQUIRED`) ou estiver logado em outra conta (`ACCOUNT_MISMATCH`), nada é enviado. O texto bruto do X e as credenciais nunca são retornados. [Detalhes](docs/readme/pt-BR/when-posting-or-authentication-fails.md)

## Opções de linha de comando

`--stdio`, `--setup`, `--login`, `--post-guard`, `--rejection-log`, `--version`, `--update-apply` e `--uninstall-setup`. [Detalhes](docs/readme/pt-BR/commands.md)

## Desenvolvimento e verificação

Somente Rust/Cargo, por meio de `cargo xtask`. Veja o [desenvolvimento](docs/readme/pt-BR/development-and-verification.md), a [verificação](docs/verification.md), as [convenções](AGENTS.md) e o [design](DESIGN.md).

## Mais documentação

- [Guia de configuração](docs/setup.md) e [configuração de contas](docs/configuration.md)
- [Artefatos de distribuição](docs/distribution.md)

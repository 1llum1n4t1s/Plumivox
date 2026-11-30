# Opções de linha de comando

As opções de `plumivox.exe` (`plumivox` no macOS). Sem opções, uma inicialização pelo terminal da instalação com o Setup mostra o guia de primeiros passos; caso contrário, o servidor MCP stdio é executado.

| Opção | Finalidade |
| --- | --- |
| `--stdio` | Executa o servidor MCP stdio (usado pelo Claude Code e pelo Codex) |
| `--setup [options]` | Registra uma conta do X de forma interativa (nome da configuração, conta padrão, nome de usuário do X) |
| `--login [--account NAME]` | Abre o Chrome com o perfil dedicado da conta para que você faça login no X manualmente (espera até você fechar a janela; no macOS, até você encerrar o Chrome com Cmd+Q) |
| `--post-guard status` ou `clear [--account NAME \| --user NAME]` | Consulta e remove a pausa de publicação |
| `--rejection-log on [--days N] \| off \| status \| show \| clear` | Registro local, com prazo limitado, do texto de rejeição do X com dados ocultados (desativado por padrão) |
| `--update-apply` | Aplica uma atualização baixada quando nenhum outro processo do Plumivox está em execução (executado no logon) |
| `--uninstall-setup [--apply]` | Remove os registros da instalação com o Setup (confira primeiro o plano e depois adicione `--apply`) |
| `--version` | Mostra a versão |
| `--help` | Mostra o uso no seu idioma |

Opções de `--setup`:

| Opção | Finalidade |
| --- | --- |
| `--check` | Verifica localmente as configurações, a pasta do perfil e o local do Chrome. O Chrome não é iniciado e não há acesso à rede |
| `--login` / `--no-login` | Fazer login logo após adicionar a conta, ou apenas mostrar como (padrão: perguntar) |
| `--settings-path <path>` | Usa este arquivo de configurações (um caminho absoluto sem links; a pasta de instalação do Setup é recusada) |
| `--account <name>` | Nome da configuração a adicionar (padrão `main`) |
| `--default-account <name>` | Conta padrão a registrar ao adicionar |
| `--set-default-account <name>` | Altera somente a conta padrão |

Códigos de saída: `--login` retorna 0 (logado como o usuário configurado), 1 (falha ou sem login), 2 (argumentos inválidos), 3 (uma conta diferente, ou não foi possível verificar). `--post-guard clear` precisa de um terminal interativo em que você digite o nome exibido (ou `all`): 0 sucesso, 1 erro de armazenamento ou uma publicação em andamento, 2 argumentos inválidos, não é um terminal ou entrada divergente. Uma configuração cujo nome contém o nome de usuário do X é salva como `<user>` e deve ser removida com `--user`. `plumivox --post-guard`, `--rejection-log` e o servidor MCP devem compartilhar `PLUMIVOX_STATE_DIR`. O idioma de exibição segue `PLUMIVOX_LANGUAGE` e depois o seu sistema operacional (nove idiomas; o texto das ferramentas MCP permanece em inglês).

O Plumivox não tem mais as opções do proxy gerenciado (`--proxy-daemon`, `--relay-log`, `--prepare-key`, `--private-key-path`, `--api-key`); elas são rejeitadas como argumentos desconhecidos.

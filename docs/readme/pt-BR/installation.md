# Instalação

## Windows: instalar com o Setup (recomendado)

1. Baixe e execute o [PlumivoxApp-win-Setup.exe](https://plumivox-updates.kagayoi.com/velopack/PlumivoxApp-win-Setup.exe). Ele é instalado por usuário e não exige direitos de administrador. O Setup é assinado digitalmente pelo autor (`Open Source Developer Yuichiro Shinozaki`).
2. Ele é instalado em `%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe` e, se as CLIs `claude` e `codex` estiverem no PATH, registra automaticamente o servidor MCP `plumivox` (argumento `--stdio`) no Claude Code (por usuário) e no Codex. Se as CLIs não foram encontradas, instale-as depois; o registro acontece no seu próximo logon ou quando você iniciar o Plumivox pelo menu Iniciar.
3. Siga as orientações exibidas na tela logo após a instalação: execute `"%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe" --setup` em um terminal para concluir a [configuração inicial](initial-setup.md), que inclui fazer login no X no Chrome. O Claude Code e o Codex podem usar o Plumivox a partir de novas sessões.

## Instalar como plugin (macOS / método legado)

Use este método no macOS (Apple Silicon) até que a distribuição do Setup comece; ele também continua funcionando no Windows.

Instale a partir do commit mais recente de `main` do repositório do GitHub. Ele não faz referência ao seu clone de desenvolvimento e não está fixado em uma tag nem em um SHA de commit.

```powershell
codex plugin marketplace add https://github.com/1llum1n4t1s/Plumivox.git --ref main
codex plugin add plumivox@plumivox-local
```

`plumivox-local` é o identificador do marketplace. Como o plugin inclui `dist/plumivox.exe` para Windows x64 e `dist/plumivox` (ARM64) para Macs com Apple Silicon, você não precisa instalar dependências nem adicionar configurações de MCP manualmente. A CI de desenvolvimento armazena os artefatos verificados no Cloudflare R2; o [procedimento de armazenamento e obtenção de artefatos](../../distribution.md) é para desenvolvedores, e os usuários do plugin não precisam de nenhuma configuração do R2.

Para atualizar, obtenha o estado mais recente de `main` e reinicie o Codex para carregá-lo. Confira a versão em `installed` na lista; não execute `add` novamente para um plugin já instalado.

```powershell
codex plugin marketplace upgrade plumivox-local
codex plugin list --marketplace plumivox-local --json
```

Para saber como registrar e atualizar a partir do GitHub, consulte a [documentação de plugins do Codex](https://developers.openai.com/plugins/build/plugins#add-a-marketplace-from-the-cli).

## Atualizações e desinstalação (Setup do Windows)

As atualizações são automáticas. Enquanto o servidor MCP está em execução, ele baixa novas versões do R2 (`https://plumivox-updates.kagayoi.com/velopack/`) e as aplica no logon do computador, somente quando o Plumivox não está em execução; se estiver, a atualização espera o próximo logon e nada é encerrado à força. O assinante é verificado antes da aplicação. Para desativar as atualizações automáticas, defina `%LOCALAPPDATA%\Kagayoi\Plumivox\app-update\app-update.json` como `{"auto_update": false}`. A atividade é registrada em `app-update.log`, na mesma pasta.

Para desinstalar, selecione o Plumivox em Configurações > Aplicativos. Isso remove apenas os registros `plumivox` do Claude Code e do Codex que apontam para esta instalação e o registro de atualização no logon. A pasta de dados de configurações e perfis (`%LOCALAPPDATA%\Kagayoi\Plumivox`, que inclui os perfis dedicados do Chrome) é mantida, assim como o servidor `plumivox` no Toolport, que você mesmo remove. Para remover apenas os registros antes, confira o plano com `plumivox.exe --uninstall-setup` e execute-o com `--uninstall-setup --apply`.

## Migrar do plugin para o Setup

O Setup substitui um registro `plumivox` de mesmo nome que aponta para o `dist` do plugin antigo ou similar por um que aponta para o local de instalação. O servidor MCP fornecido pelo próprio plugin (`plumivox@plumivox-local`) é um registro separado; portanto, para evitar que o Plumivox seja iniciado por duas vias, desative-o ou remova o plugin: no Codex, adicione `enabled = false` como mostrado abaixo (ou remova o plugin); no Claude Code, desative-o ou desinstale-o em `/plugin`. O Codex dá preferência a um registro de mesmo nome em relação ao MCP do plugin, mas o Claude Code pode iniciar ambos.

O Setup nunca edita as configurações do Codex ou do Claude Code nem os registros do Toolport; ele apenas avisa (no guia exibido quando você inicia o Plumivox, em `app-update.log` e como `legacyPlugins` em `app-update\setup-registration.json`).

## Usar o Plumivox por meio do Toolport

Você pode registrar apenas o servidor MCP no Toolport. O Plumivox não modifica os registros do Toolport, então adicione você mesmo este servidor stdio. Não use um clone de desenvolvimento nem um cache de instalação com versão.

- Nome: `plumivox`
- Comando: versão Setup: `%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe` (expandido; `current` permanece o mesmo entre atualizações; não copie o executável para outro lugar, pois uma cópia nunca é atualizada). Versão plugin: `<fetched root>/dist/plumivox.exe` (Windows) ou `<fetched root>/dist/plumivox` (macOS), em que a raiz é mostrada por `codex plugin marketplace list` para `plumivox-local`
- Argumentos: `--stdio`
- Diretório de trabalho: o seu diretório pessoal
- Tempo limite da solicitação: 300000 milissegundos (as leituras no navegador podem demorar)

Ative-o no perfil do Toolport que o Codex usa, confirme as 9 ferramentas com `toolport_search_tools` usando `server="plumivox"`, chame `list_accounts` e depois desative a conexão direta. Para a versão plugin, mantenha o plugin ativado por causa da skill de configuração dele e adicione isto ao `config.toml` do Codex; depois reinicie o Codex:

```toml
[plugins."plumivox@plumivox-local".mcp_servers.plumivox]
enabled = false
```

Para atualizar a versão plugin, primeiro desative `plumivox` no Toolport para que o executável não fique bloqueado, execute `codex plugin marketplace upgrade plumivox-local` e reative-o.

### Ignorar o registro direto (versão Setup)

Por cliente (Claude Code `~/.claude.json`, Codex `~/.codex/config.toml`), o Setup ignora o registro direto somente quando o gateway do Toolport está registrado e existe, e o registro do Toolport tem, nos perfis desse gateway, um servidor ativado cujo `command` tem como nome de arquivo (sem diferenciar maiúsculas de minúsculas e sem `.exe`) `plumivox` e que é iniciado com `--stdio`. Quando isso não pode ser determinado, o Setup registra diretamente. O Setup nunca readiciona clientes que você removeu nem servidores que você desativou no Toolport, e nunca remove registros diretos: se você adicionou o Toolport depois, remova-os com `codex mcp remove plumivox` e `claude mcp remove plumivox --scope user`.

Se esse servidor do Toolport iniciar um executável diferente do deste Setup (um `dist` de plugin antigo, uma cópia etc.), o Setup ainda ignora o registro direto, mas avisa no guia de inicialização e em `app-update.log`. Aponte o comando para `%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe`; o aviso desaparece na próxima inicialização. No Codex, é o registro direto que suprime o MCP do plugin antigo; portanto, se o Setup o ignorar e o plugin antigo ainda estiver ativado, o Plumivox pode iniciar duas vezes; desative ou remova o plugin.

Defina `mcp_registration` em `app-update\app-update.json` na pasta de dados:

| Valor | Comportamento |
|---|---|
| `auto` (padrão) | Ignora quando o Toolport fornece o Plumivox. |
| `direct` | Sempre registra diretamente. |
| `off` | Nunca adiciona registros automaticamente; a desinstalação ainda os remove. |

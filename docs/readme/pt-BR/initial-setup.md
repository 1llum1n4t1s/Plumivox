# Configuração inicial

O Plumivox lê e publica por meio de um Chrome que tem um perfil dedicado para cada conta. A configuração tem duas partes: registrar a conta e fazer login você mesmo no X nesse Chrome. Nenhum segredo passa pela conversa. Para o passo a passo completo, consulte o [guia de configuração](../../setup.md).

## 1. Registrar a conta

Execute `plumivox.exe --setup` (para a instalação com o Setup, `"%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe" --setup`; para o plugin, o `dist/plumivox.exe` ou `dist/plumivox` incluído). Você também pode pedir ao Claude Code ou ao Codex para «configurar o Plumivox» e a skill `setup-plumivox` incluída guiará você. Ele pergunta, em ordem:

1. O nome da configuração da conta (padrão `main`). É um nome para a configuração, não o seu nome de usuário do X.
2. A conta padrão, somente quando já existem configurações e nenhuma é a padrão. A primeira conta se torna a padrão automaticamente.
3. O seu nome de usuário do X (sem `@`, de 1 a 15 letras, dígitos ou sublinhados).
4. Se deve abrir o Chrome agora para fazer login (`--login` o inicia sem perguntar, `--no-login` apenas mostra como).

O mesmo nome de usuário do X sob um segundo nome de configuração é recusado (`USER_DUPLICATE`), e uma configuração existente nunca é sobrescrita. Para alterar apenas a conta padrão depois, execute `--setup --set-default-account <name>`.

## 2. Fazer login no X

`plumivox --login [--account NAME]` abre uma janela do Chrome com o perfil dedicado dessa conta na página de login do X. Você digita o nome de usuário, a senha e o código de dois fatores nessa janela; o Plumivox não se conecta ao navegador enquanto você faz isso, espera sem limite de tempo até você fechar a janela do Chrome e depois verifica uma única vez, sem janela, se a conta logada é o usuário configurado. Esse Chrome é iniciado sem porta de depuração porque o X não aceitou a verificação por telefone e senha em um navegador com porta de depuração. No macOS, fechar a última janela não encerra o Chrome; encerre-o com Cmd+Q. Se outro Chrome estiver usando o perfil, feche-o e execute o comando novamente. O login permanece no perfil dedicado.

Se você tiver feito login com uma conta diferente, `--login` termina com o código 3; saia da conta no Chrome desse perfil e execute `--login` novamente. Códigos de saída: 0 logado como o usuário configurado, 1 falha ou sem login, 2 argumentos inválidos, 3 uma conta diferente ou não foi possível verificar. Se a sessão expirar depois, execute `--login` novamente.

## 3. Verificar sem publicar

`plumivox --setup --check` verifica o arquivo de configurações, a conta e o nome de usuário, a pasta do perfil, o local do Google Chrome e as permissões de arquivo. Ele não inicia o Chrome, não usa a rede, não publica nem faz login. Para verificar o login em si, reinicie o seu cliente MCP e peça à IA que chame `list_accounts` (`browserProfile` deve ser `present`) e `check_session`, que deve retornar `signedIn: true` e `userMatches: true`. `check_session` apenas abre a página inicial do X em um Chrome em segundo plano e o fecha; não publica nada.

## Onde ficam as configurações

Somente `user_name` e a conta padrão são armazenados. No Windows, o arquivo de configurações é `%LOCALAPPDATA%\Kagayoi\Plumivox\settings.json` e, no macOS, `~/Library/Application Support/Kagayoi/Plumivox/settings.json`. Um `~/dev/Secret/secrets.json` existente é usado se estiver presente, e `PLUMIVOX_SECRETS_FILE` seleciona outro arquivo. Consulte a [configuração](../../configuration.md) para as regras de precedência.

Se existir a seção `twitterapi_io` de uma versão anterior e `x_accounts` não existir, a configuração copia dela somente os nomes das configurações, os nomes de usuário e a conta padrão. O Plumivox não usa mais essa seção, nunca lê seus valores secretos e nunca a exclui nem exclui arquivos mais antigos; remova você mesmo o que não precisar mais.

## Várias contas

Cada conta tem o seu próprio nome de usuário do X e o seu próprio perfil do Chrome (nomeado a partir do nome de usuário), de modo que os logins nunca se misturam. Duas configurações com o mesmo nome de usuário do X são recusadas com `ACCOUNT_DUPLICATE` e nada é enviado. Se um perfil estiver logado em outra conta do X, a leitura e a publicação param com `ACCOUNT_MISMATCH`; saia no Chrome e entre como o usuário configurado com `--login`.

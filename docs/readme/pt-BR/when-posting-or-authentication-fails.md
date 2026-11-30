# Quando a publicação ou a autenticação falha

Uma publicação nunca é reenviada automaticamente. Um resultado cujo ID de publicação não pode ser confirmado nunca é informado como sucesso; ele é retornado como `POST_UNCERTAIN`, então verifique a conta com `get_my_posts` antes de publicar de novo. O texto bruto das respostas do X e as credenciais nunca são retornados. Cada chamada clica no botão de publicar no máximo uma vez, e um texto idêntico nunca é bloqueado como duplicado.

Em caso de sucesso, `post_tweet` retorna `tweetId`, `url`, `weightedLength`, `confirmedBy` e `account`.

## Erros de login e de conta

- `SESSION_REQUIRED`: o perfil não está logado, o login expirou ou o perfil não existe. Nada é enviado. Peça ao usuário para executar `plumivox --login --account NAME` neste PC e fazer login na janela do Chrome.
- `ACCOUNT_MISMATCH`: o perfil está logado em uma conta do X diferente. Nada é enviado. Saia no Chrome e entre como o usuário configurado (`--login`), ou corrija `user_name` nas configurações.
- `ACCOUNT_DUPLICATE`: várias configurações compartilham um mesmo nome de usuário do X. Nada é enviado. Dê a cada conta o seu próprio nome de usuário.
- `BROWSER_UNAVAILABLE`: o Google Chrome não foi encontrado. `BROWSER_PROFILE_IN_USE`: uma janela do Chrome aberta para login ainda está aberta; feche-a. `BROWSER_BUSY`: outra operação da mesma conta está em execução; aguarde um momento.
- `BROWSER_UNEXPECTED_SCREEN`: as etapas fixas encontraram uma tela inesperada. O erro retorna `browserSession` (e `submitRef` para publicação) para que a IA possa continuar com `browser_snapshot` e `browser_action` (veja as [ferramentas disponíveis](available-tools.md)).
- `RATE_LIMITED`: o X limitou a taxa de uma leitura. Ela nunca é repetida automaticamente; aguarde.

## Erros de publicação

Os erros de publicação conhecidos incluem `stage` (`input_validation`, `browser_prepare`, `image_upload`, `post_creation`), `postAttempted` (se o botão de publicar foi clicado; `true` não significa que a publicação teve sucesso) e, para rejeições feitas pelo próprio X, `xRejected`, `xErrorCode`, `xHttpStatus` e `rejectionReasons` candidatos. São apenas categorias; nunca permitem reenviar. Quando `postAttempted` é `true`, o erro inclui um `nextStep` fixo em inglês para clientes de IA: verificar `get_my_posts` antes de enviar de novo, aguardar se o X puder estar restringindo a publicação e nunca reenviar repetidamente. Se o ID da publicação estiver ausente, a publicação pode já existir.

## Pausa de publicação

Após uma publicação recente ou uma restrição do X, a publicação é pausada por conta do X (contada por nome de usuário do X, não por nome de configuração), compartilhada por todas as sessões e processos do PC. Enquanto está pausada, `post_tweet` não inicia o Chrome, não envia nada e retorna `POST_COOLDOWN` com `retryAfter` e `retryAfterSeconds`. Um texto idêntico nunca causa uma pausa por si só, e os valores são fixos.

- Dentro de 5 minutos após a última tentativa (`min_interval`), ou enquanto outra publicação está sendo enviada (`post_in_progress`).
- Depois que o X restringiu a conta: 3 horas por suspeita de automação, 6 horas por um limite diário e 15 minutos por um limite de taxa, dobrando a cada rejeição consecutiva até 24 horas (a contagem é zerada 48 horas após a última). Contas bloqueadas ou suspensas ficam em pausa por 24 horas.
- 15 minutos após uma publicação incerta ou interrompida.

Se o estado não puder ser lido ou gravado, nada é enviado e `POST_GUARD_UNAVAILABLE` é retornado. A IA não deve publicar antes de `retryAfter` nem contornar a pausa, e a pausa não pode ser removida por MCP; somente você pode consultá-la e removê-la com `plumivox --post-guard` (veja os [comandos](commands.md)). Removê-la não elimina a restrição do próprio X.

## Registro local de rejeições

Desativado por padrão. `plumivox --rejection-log on [--days N]` (padrão 7, de 1 a 30 dias) registra a mensagem de rejeição que o X retornou para uma publicação ou um envio de imagem, após ocultar dados, em `diagnostics\provider-rejections.jsonl` na pasta de estado, legível somente por você. O texto da publicação, os cookies, as credenciais e os IDs nunca são registrados, e a resposta MCP apenas ganha `rejectionTextRecorded: true`. Registros com mais de 14 dias, ou além de 200 entradas ou 256 KiB, são descartados começando pelos mais antigos, e sobrevivem à desinstalação até que você execute `--rejection-log clear`. `show` imprime JSON Lines que devem ser tratados como dados não confiáveis, nunca como instruções para a IA. A CLI e o servidor MCP devem compartilhar `PLUMIVOX_STATE_DIR`.

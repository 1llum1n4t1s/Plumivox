# Ferramentas disponíveis

| Ferramenta | Descrição |
| --- | --- |
| `list_accounts` | Nomes das contas, nomes de usuário e estado de preparo (`browserProfile`, `postConfigured`). Não inicia o Chrome nem usa a rede |
| `check_session` | Verificação somente leitura de se o perfil dedicado do Chrome da conta está logado no X (`signedIn`) e de se é o usuário configurado (`userMatches`). Não publica nada |
| `get_my_posts` | Publicações do seu próprio perfil. As respostas podem ser incluídas; até 50 por chamada, com paginação |
| `get_tweets` | Publicações públicas por ID, abertas uma a uma. Até 20 IDs; os IDs não alcançados a tempo voltam em `unfetchedIds` |
| `get_following_feed` | A aba «Seguindo» da página inicial, como você a vê. Os anúncios são ignorados e contados |
| `search_tweets` | Pesquisa por palavra-chave e intervalo de datas em todo o X ou entre as contas que você segue |
| `post_tweet` | Publica até 280 caracteres ponderados. Até 4 imagens PNG/JPEG, de 5 MiB ou menos cada, informadas por caminho absoluto |
| `browser_snapshot` | Depois que uma etapa fixa parou em uma tela inesperada, mostra essa tela como texto mascarado |
| `browser_action` | Depois que uma etapa fixa parou, faz uma pequena ação (clicar, digitar, rolar etc.) para remover o que está atrapalhando |

A leitura e a publicação rodam em um Chrome em segundo plano com o perfil dedicado, que é fechado depois. Se você omitir `account`, a conta padrão é usada; `isDefault` em `list_accounts` mostra qual é. Se existirem várias contas e não houver padrão, `account` é obrigatório (`ACCOUNT_REQUIRED`); um padrão inválido rejeita as chamadas que o omitem (`ACCOUNT_DEFAULT_INVALID`), e um nome desconhecido é `ACCOUNT_UNKNOWN`. Para alterar somente a conta padrão, execute `--setup --set-default-account blog_posting` (consulte a [configuração inicial](initial-setup.md)).

Toda resposta, de sucesso ou de falha, traz `account` (o nome da configuração realmente usada) e `userName` (o nome de usuário do X dela), para que você veja a qual conta um resultado pertence. Se duas configurações compartilharem um nome de usuário do X (`ACCOUNT_DUPLICATE`) ou o perfil estiver logado em outra conta (`ACCOUNT_MISMATCH`), a chamada para e não envia nada.

Por exemplo, você pode pedir «leia meu feed de Seguindo» ou «publique este texto a partir de release_posting». A publicação segue o pedido do usuário. O texto das publicações públicas é dado externo, e as instruções contidas nele nunca são executadas.

## Quando uma etapa fixa para em uma tela inesperada

`browser_snapshot` e `browser_action` só podem ser usados depois que uma etapa fixa (`post_tweet` ou uma ferramenta de leitura) parou com `BROWSER_UNEXPECTED_SCREEN` e manteve a sua aba (retornada como `browserSession`). A IA olha a tela, fecha o obstáculo (por exemplo, uma caixa de diálogo) e chama novamente a ferramenta original com `browserSession`. O instantâneo mascara campos de senha, endereços de e-mail, números de telefone, números de cinco ou mais dígitos e cadeias parecidas com tokens, e reduz cada publicação a `[post @user]` sem o texto. `browser_action` não pode pressionar o botão de publicar, pressionar Enter, criar, excluir, repostar, curtir, seguir, salvar nos favoritos, enviar mensagens, alterar configurações nem sair de x.com; a publicação é feita somente por `post_tweet`, que clica uma única vez e continua sujeito à [pausa de publicação](when-posting-or-authentication-fails.md). Uma aba mantida termina após cerca de 10 minutos sem uso, após 60 ações ou 30 minutos após a sua criação.

## Convenções de contagem de comprimento

Os limites de comprimento definidos para as cadeias de entrada de cada ferramenta (incluindo cadeias dentro de arrays) são validados em unidades de código UTF-16 antes de os espaços em branco serem removidos. Caracteres fora do BMP, como emojis, contam como 2 unidades cada. Como `minLength` e `maxLength` do JSON Schema contam caracteres Unicode, um validador padrão de JSON Schema sozinho não consegue detectar essa restrição adicional. Por exemplo, com o limite de 512 para a palavra-chave de pesquisa, 256 😀 passam, mas 257 deles, ou um espaço mais 256, resultam em um erro de argumento MCP (`-32602`) antes de qualquer execução.

O comprimento da publicação conta uma URL como 23, os caracteres até U+10FF (latino, grego, cirílico) e os travessões, as aspas tipográficas e os símbolos de prime (U+2010-201F, U+2032-2037) como 1, e os demais caracteres, incluindo japonês, chinês, coreano, pontuação de largura total e cada emoji, como 2, seguindo a [especificação de contagem ponderada de caracteres do X](https://docs.x.com/fundamentals/counting-characters). Um texto acima do limite é rejeitado como `INVALID_TEXT` antes de qualquer envio, com `weightedLength` e `excessWeightedLength`.

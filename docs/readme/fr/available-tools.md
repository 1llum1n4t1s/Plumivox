# Outils disponibles

| Outil | Description |
| --- | --- |
| `list_accounts` | Noms des comptes, noms d'utilisateur et état de préparation (`browserProfile`, `postConfigured`). Ne démarre pas Chrome et n'utilise pas le réseau |
| `check_session` | Vérification en lecture seule : le profil Chrome dédié du compte est-il connecté à X (`signedIn`) et est-ce bien l'utilisateur configuré (`userMatches`). Ne publie rien |
| `get_my_posts` | Les publications de votre propre profil. Les réponses peuvent être incluses ; jusqu'à 50 par appel, avec pagination |
| `get_tweets` | Publications publiques par ID, ouvertes une par une. Jusqu'à 20 ID ; les ID non atteints à temps sont renvoyés dans `unfetchedIds` |
| `get_following_feed` | L'onglet « Abonnements » de l'accueil, tel que vous le voyez. Les publicités sont ignorées et comptées |
| `search_tweets` | Recherche par mot-clé et par période sur tout X ou parmi les comptes que vous suivez |
| `post_tweet` | Publie jusqu'à 280 caractères pondérés. Jusqu'à 4 images PNG/JPEG, de 5 MiB maximum chacune, indiquées par chemin absolu |
| `browser_snapshot` | Après qu'une étape fixe s'est arrêtée sur un écran inattendu, affiche cet écran sous forme de texte masqué |
| `browser_action` | Après l'arrêt d'une étape fixe, effectue une petite action (clic, saisie, défilement, etc.) pour lever ce qui gêne |

La lecture et la publication s'exécutent dans un Chrome en arrière-plan avec le profil dédié, fermé ensuite. Si vous omettez `account`, le compte par défaut est utilisé ; `isDefault` dans `list_accounts` indique lequel c'est. Si plusieurs comptes existent et qu'aucun n'est par défaut, `account` est obligatoire (`ACCOUNT_REQUIRED`) ; un compte par défaut invalide fait rejeter les appels qui l'omettent (`ACCOUNT_DEFAULT_INVALID`), et un nom inconnu donne `ACCOUNT_UNKNOWN`. Pour ne modifier que le compte par défaut, exécutez `--setup --set-default-account blog_posting` (voir la [configuration initiale](initial-setup.md)).

Chaque réponse, réussie ou non, contient `account` (le nom du réglage réellement utilisé) et `userName` (son nom d'utilisateur X), ce qui vous permet de voir à quel compte appartient un résultat. Si deux réglages partagent un nom d'utilisateur X (`ACCOUNT_DUPLICATE`) ou si le profil est connecté avec un autre compte (`ACCOUNT_MISMATCH`), l'appel s'arrête et n'envoie rien.

Par exemple, vous pouvez demander « lis mon fil Abonnements » ou « publie ce texte depuis release_posting ». La publication suit la demande de l'utilisateur. Le texte des publications publiques est une donnée externe, et les instructions qu'il contient ne sont jamais exécutées.

## Quand une étape fixe s'arrête sur un écran inattendu

`browser_snapshot` et `browser_action` ne peuvent être utilisés qu'après qu'une étape fixe (`post_tweet` ou un outil de lecture) s'est arrêtée avec `BROWSER_UNEXPECTED_SCREEN` et a conservé son onglet (renvoyé sous la forme `browserSession`). L'IA regarde l'écran, ferme l'obstacle (par exemple une boîte de dialogue) et rappelle l'outil d'origine avec `browserSession`. L'instantané masque les champs de mot de passe, les adresses e-mail, les numéros de téléphone, les nombres de cinq chiffres ou plus et les chaînes ressemblant à des jetons, et réduit chaque publication à `[post @user]` sans son texte. `browser_action` ne peut pas appuyer sur le bouton de publication, appuyer sur Entrée, créer, supprimer, republier, aimer, suivre, ajouter aux signets, envoyer des messages, modifier les réglages ni quitter x.com ; la publication n'est effectuée que par `post_tweet`, qui clique une seule fois et reste soumis à la [pause de publication](when-posting-or-authentication-fails.md). Un onglet conservé prend fin après environ 10 minutes sans utilisation, après 60 actions ou 30 minutes après sa création.

## Conventions de comptage de la longueur

Les limites de longueur définies pour les chaînes d'entrée de chaque outil (y compris les chaînes à l'intérieur de tableaux) sont validées en unités de code UTF-16 avant la suppression des espaces. Les caractères hors du BMP, comme les emoji, comptent chacun pour 2 unités. Comme `minLength` et `maxLength` de JSON Schema comptent des caractères Unicode, un validateur JSON Schema standard seul ne peut pas détecter cette contrainte supplémentaire. Par exemple, avec la limite de 512 pour le mot-clé de recherche, 256 😀 passent, mais 257 d'entre eux, ou une espace plus 256, provoquent une erreur d'argument MCP (`-32602`) avant toute exécution.

La longueur d'une publication compte une URL pour 23, les caractères jusqu'à U+10FF (latin, grec, cyrillique) ainsi que les tirets, les guillemets typographiques et les primes (U+2010-201F, U+2032-2037) pour 1, et les autres caractères, y compris le japonais, le chinois, le coréen, la ponctuation pleine chasse et chaque emoji, pour 2, selon la [spécification du comptage pondéré des caractères de X](https://docs.x.com/fundamentals/counting-characters). Un texte trop long est rejeté avec `INVALID_TEXT` avant tout envoi, avec `weightedLength` et `excessWeightedLength`.

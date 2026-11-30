# En cas d'échec de la publication ou de l'authentification

Une publication n'est jamais renvoyée automatiquement. Un résultat dont l'ID de publication ne peut pas être confirmé n'est jamais signalé comme un succès ; il est renvoyé sous la forme `POST_UNCERTAIN` : vérifiez donc le compte avec `get_my_posts` avant de publier à nouveau. Le texte brut des réponses de X et les identifiants ne sont jamais renvoyés. Chaque appel clique au plus une fois sur le bouton de publication, et un texte identique n'est jamais bloqué comme doublon.

En cas de succès, `post_tweet` renvoie `tweetId`, `url`, `weightedLength`, `confirmedBy` et `account`.

## Erreurs de connexion et de compte

- `SESSION_REQUIRED` : le profil n'est pas connecté, la connexion a expiré ou le profil n'existe pas. Rien n'est envoyé. Demandez à l'utilisateur d'exécuter `plumivox --login --account NAME` sur ce PC et de se connecter dans la fenêtre Chrome.
- `ACCOUNT_MISMATCH` : le profil est connecté avec un autre compte X. Rien n'est envoyé. Déconnectez-vous dans Chrome et reconnectez-vous avec l'utilisateur configuré (`--login`), ou corrigez `user_name` dans les réglages.
- `ACCOUNT_DUPLICATE` : plusieurs réglages partagent un même nom d'utilisateur X. Rien n'est envoyé. Donnez à chaque compte son propre nom d'utilisateur.
- `BROWSER_UNAVAILABLE` : Google Chrome est introuvable. `BROWSER_PROFILE_IN_USE` : une fenêtre Chrome ouverte pour la connexion est toujours ouverte ; fermez-la. `BROWSER_BUSY` : une autre opération du même compte est en cours ; patientez un instant.
- `BROWSER_UNEXPECTED_SCREEN` : les étapes fixes ont rencontré un écran inattendu. L'erreur renvoie `browserSession` (et `submitRef` pour la publication) afin que l'IA puisse continuer avec `browser_snapshot` et `browser_action` (voir les [outils disponibles](available-tools.md)).
- `RATE_LIMITED` : X a limité le débit d'une lecture. Elle n'est jamais retentée automatiquement ; attendez.

## Erreurs de publication

Les erreurs de publication connues comprennent `stage` (`input_validation`, `browser_prepare`, `image_upload`, `post_creation`), `postAttempted` (indique si le bouton de publication a été cliqué ; `true` ne signifie pas que la publication a réussi) et, pour les rejets émis par X lui-même, `xRejected`, `xErrorCode`, `xHttpStatus` et des `rejectionReasons` candidats. Ce ne sont que des catégories ; elles ne permettent jamais de renvoyer. Lorsque `postAttempted` vaut `true`, l'erreur inclut un `nextStep` fixe en anglais à l'intention des clients IA : vérifier `get_my_posts` avant de renvoyer, attendre si X restreint peut-être la publication, et ne jamais renvoyer de façon répétée. Si l'ID de publication est absent, la publication existe peut-être déjà.

## Pause de publication

Après une publication récente ou une restriction de X, la publication est mise en pause par compte X (compté par nom d'utilisateur X, non par nom de réglage), de façon partagée entre toutes les sessions et tous les processus du PC. Pendant la pause, `post_tweet` ne démarre pas Chrome, n'envoie rien et renvoie `POST_COOLDOWN` avec `retryAfter` et `retryAfterSeconds`. Un texte identique ne provoque jamais à lui seul une pause, et les valeurs sont fixes.

- Dans les 5 minutes suivant la dernière tentative (`min_interval`), ou pendant qu'une autre publication est en cours d'envoi (`post_in_progress`).
- Après une restriction du compte par X : 3 heures en cas de suspicion d'automatisation, 6 heures pour une limite quotidienne et 15 minutes pour une limite de débit, avec doublement à chaque rejet consécutif jusqu'à 24 heures (le compteur est remis à zéro 48 heures après le dernier). Les comptes verrouillés ou suspendus sont mis en pause 24 heures.
- 15 minutes après une publication incertaine ou interrompue.

Si l'état ne peut pas être lu ou écrit, rien n'est envoyé et `POST_GUARD_UNAVAILABLE` est renvoyé. L'IA ne doit pas publier avant `retryAfter` ni contourner la pause, et la pause ne peut pas être levée via MCP ; vous seul pouvez la consulter et la lever avec `plumivox --post-guard` (voir les [commandes](commands.md)). La lever ne supprime pas la restriction propre à X.

## Journal local des rejets

Désactivé par défaut. `plumivox --rejection-log on [--days N]` (7 par défaut, de 1 à 30 jours) enregistre le message de rejet renvoyé par X pour une publication ou un envoi d'image, après expurgation, dans `diagnostics\provider-rejections.jsonl` sous le dossier d'état, lisible par vous seul. Le texte de la publication, les cookies, les identifiants et les ID ne sont jamais enregistrés, et la réponse MCP ajoute seulement `rejectionTextRecorded: true`. Les enregistrements de plus de 14 jours, ou au-delà de 200 entrées ou de 256 KiB, sont supprimés en commençant par les plus anciens, et ils survivent à la désinstallation jusqu'à ce que vous exécutiez `--rejection-log clear`. `show` affiche du JSON Lines qui doit être traité comme une donnée non fiable, jamais comme des instructions pour l'IA. La CLI et le serveur MCP doivent partager `PLUMIVOX_STATE_DIR`.

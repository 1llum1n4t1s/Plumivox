# Configuration initiale

Plumivox lit et publie via un Chrome qui dispose d'un profil dédié pour chaque compte. La configuration comporte deux parties : enregistrer le compte, puis vous connecter vous-même à X dans ce Chrome. Aucun secret ne transite jamais par la conversation. Pour le déroulé complet, consultez le [guide de configuration](../../setup.md).

## 1. Enregistrer le compte

Lancez `plumivox.exe --setup` (pour l'installation avec Setup, `"%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe" --setup` ; pour le plugin, le `dist/plumivox.exe` ou `dist/plumivox` fourni). Vous pouvez aussi demander à Claude Code ou à Codex de « configurer Plumivox » et la skill `setup-plumivox` fournie vous guidera. Il demande, dans l'ordre :

1. Le nom du réglage du compte (par défaut `main`). C'est un nom pour le réglage, pas votre nom d'utilisateur X.
2. Le compte par défaut, uniquement lorsque des réglages existent déjà et qu'aucun n'est le compte par défaut. Le premier compte devient automatiquement le compte par défaut.
3. Votre nom d'utilisateur X (sans `@`, de 1 à 15 lettres, chiffres ou tirets bas).
4. S'il faut ouvrir Chrome maintenant pour vous connecter (`--login` le lance sans demander, `--no-login` indique seulement comment faire).

Le même nom d'utilisateur X sous un second nom de réglage est refusé (`USER_DUPLICATE`), et un réglage existant n'est jamais écrasé. Pour ne modifier plus tard que le compte par défaut, exécutez `--setup --set-default-account <name>`.

## 2. Se connecter à X

`plumivox --login [--account NAME]` ouvre une fenêtre Chrome avec le profil dédié de ce compte sur la page de connexion de X. Vous saisissez vous-même le nom d'utilisateur, le mot de passe et le code d'authentification à deux facteurs dans cette fenêtre ; Plumivox ne se connecte pas au navigateur pendant ce temps, attend sans limite de durée que vous fermiez la fenêtre Chrome, puis vérifie une seule fois, sans fenêtre, que le compte connecté est l'utilisateur configuré. Ce Chrome est lancé sans port de débogage, car X n'a pas accepté la vérification par numéro de téléphone et mot de passe dans un navigateur avec port de débogage. Sous macOS, fermer la dernière fenêtre ne termine pas Chrome ; quittez-le avec Cmd+Q. Si un autre Chrome utilise le profil, fermez-le et relancez la commande. La connexion reste dans le profil dédié.

Si vous étiez connecté avec un autre compte, `--login` se termine avec le code 3 ; déconnectez-vous dans le Chrome de ce profil et relancez `--login`. Codes de sortie : 0 connecté en tant qu'utilisateur configuré, 1 échec ou non connecté, 2 arguments invalides, 3 un autre compte ou vérification impossible. Si la session expire plus tard, relancez `--login`.

## 3. Vérifier sans publier

`plumivox --setup --check` vérifie le fichier de réglages, le compte et le nom d'utilisateur, le dossier du profil, l'emplacement de Google Chrome et les permissions de fichiers. Il ne démarre pas Chrome, n'utilise pas le réseau, ne publie pas et ne se connecte pas. Pour vérifier la connexion elle-même, redémarrez votre client MCP et demandez à l'IA d'appeler `list_accounts` (`browserProfile` doit valoir `present`) et `check_session`, qui doit renvoyer `signedIn: true` et `userMatches: true`. `check_session` ouvre seulement la page d'accueil de X dans un Chrome en arrière-plan et le ferme ; il ne publie rien.

## Où sont stockés les réglages

Seuls `user_name` et le compte par défaut sont stockés. Sous Windows, le fichier de réglages est `%LOCALAPPDATA%\Kagayoi\Plumivox\settings.json`, et sous macOS `~/Library/Application Support/Kagayoi/Plumivox/settings.json`. Un `~/dev/Secret/secrets.json` existant est utilisé s'il est présent, et `PLUMIVOX_SECRETS_FILE` permet de choisir un autre fichier. Consultez la [configuration](../../configuration.md) pour les règles de priorité.

Si la section `twitterapi_io` d'une version antérieure existe et que `x_accounts` n'existe pas, la configuration n'en copie que les noms de réglages, les noms d'utilisateur et le compte par défaut. Plumivox n'utilise plus cette section, ne lit jamais ses valeurs secrètes et ne la supprime jamais, pas plus que les anciens fichiers ; supprimez vous-même ce dont vous n'avez plus besoin.

## Plusieurs comptes

Chaque compte a son propre nom d'utilisateur X et son propre profil Chrome (nommé d'après le nom d'utilisateur), de sorte que les connexions ne se mélangent jamais. Deux réglages ayant le même nom d'utilisateur X sont refusés avec `ACCOUNT_DUPLICATE` et rien n'est envoyé. Si un profil est connecté avec un autre compte X, la lecture et la publication s'arrêtent avec `ACCOUNT_MISMATCH` ; déconnectez-vous dans Chrome et reconnectez-vous avec l'utilisateur configuré grâce à `--login`.

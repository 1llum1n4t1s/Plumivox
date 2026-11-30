# Installation

## Windows : installer avec Setup (recommandé)

1. Téléchargez et lancez [PlumivoxApp-win-Setup.exe](https://plumivox-updates.kagayoi.com/velopack/PlumivoxApp-win-Setup.exe). Il s'installe par utilisateur et ne nécessite pas de droits d'administrateur. Setup est signé numériquement par l'auteur (`Open Source Developer Yuichiro Shinozaki`).
2. Il s'installe dans `%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe` et, si les CLI `claude` et `codex` sont dans le PATH, enregistre automatiquement le serveur MCP `plumivox` (argument `--stdio`) auprès de Claude Code (par utilisateur) et de Codex. Si les CLI n'ont pas été trouvées, installez-les plus tard ; l'enregistrement a lieu à votre prochaine ouverture de session ou lorsque vous lancez Plumivox depuis le menu Démarrer.
3. Suivez les indications affichées à l'écran juste après l'installation : lancez `"%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe" --setup` dans un terminal pour terminer la [configuration initiale](initial-setup.md), qui comprend la connexion à X dans Chrome. Claude Code et Codex peuvent utiliser Plumivox dans les nouvelles sessions.

## Installer comme plugin (macOS / méthode héritée)

Utilisez cette méthode sous macOS (Apple Silicon) jusqu'au début de la distribution de Setup ; elle continue aussi de fonctionner sous Windows.

Installez à partir du dernier commit de `main` du dépôt GitHub. Elle ne fait pas référence à votre clone de développement et n'est pas figée sur une étiquette ni sur un SHA de commit.

```powershell
codex plugin marketplace add https://github.com/1llum1n4t1s/Plumivox.git --ref main
codex plugin add plumivox@plumivox-local
```

`plumivox-local` est l'identifiant de la place de marché. Comme le plugin embarque `dist/plumivox.exe` pour Windows x64 et `dist/plumivox` (ARM64) pour les Mac Apple Silicon, vous n'avez pas besoin d'installer des dépendances ni d'ajouter manuellement des réglages MCP. La CI de développement stocke les artefacts vérifiés dans Cloudflare R2 ; la [procédure de stockage et de récupération des artefacts](../../distribution.md) s'adresse aux développeurs, et les utilisateurs du plugin n'ont besoin d'aucun réglage R2.

Pour mettre à jour, récupérez l'état le plus récent de `main`, puis redémarrez Codex pour le charger. Vérifiez la version sous `installed` dans la liste ; n'exécutez pas `add` à nouveau pour un plugin déjà installé.

```powershell
codex plugin marketplace upgrade plumivox-local
codex plugin list --marketplace plumivox-local --json
```

Pour savoir comment enregistrer et mettre à jour depuis GitHub, consultez la [documentation des plugins Codex](https://developers.openai.com/plugins/build/plugins#add-a-marketplace-from-the-cli).

## Mises à jour et désinstallation (Setup Windows)

Les mises à jour sont automatiques. Tant que le serveur MCP est en cours d'exécution, il télécharge les nouvelles versions depuis R2 (`https://plumivox-updates.kagayoi.com/velopack/`) et les applique à l'ouverture de session de l'ordinateur, uniquement lorsque Plumivox n'est pas en cours d'exécution ; s'il l'est, la mise à jour attend la prochaine ouverture de session et rien n'est arrêté de force. Le signataire est vérifié avant l'application. Pour désactiver les mises à jour automatiques, définissez `%LOCALAPPDATA%\Kagayoi\Plumivox\app-update\app-update.json` sur `{"auto_update": false}`. L'activité est consignée dans `app-update.log`, dans le même dossier.

Pour désinstaller, sélectionnez Plumivox dans Paramètres > Applications. Cela supprime uniquement les enregistrements `plumivox` de Claude Code et de Codex qui pointent vers cette installation, ainsi que l'enregistrement de mise à jour à l'ouverture de session. Le dossier de données des réglages et des profils (`%LOCALAPPDATA%\Kagayoi\Plumivox`, qui comprend les profils Chrome dédiés) est conservé, de même que le serveur `plumivox` dans Toolport, que vous supprimez vous-même. Pour ne retirer que les enregistrements au préalable, vérifiez le plan avec `plumivox.exe --uninstall-setup` et exécutez-le avec `--uninstall-setup --apply`.

## Migrer du plugin vers Setup

Setup remplace un enregistrement `plumivox` du même nom qui pointe vers le `dist` de l'ancien plugin ou similaire par un enregistrement qui pointe vers l'emplacement d'installation. Le serveur MCP fourni par le plugin lui-même (`plumivox@plumivox-local`) est un enregistrement distinct ; pour éviter de démarrer Plumivox par deux voies, désactivez-le ou supprimez le plugin : dans Codex, ajoutez `enabled = false` comme indiqué ci-dessous (ou supprimez le plugin) ; dans Claude Code, désactivez-le ou désinstallez-le depuis `/plugin`. Codex donne la priorité à un enregistrement du même nom sur le MCP du plugin, mais Claude Code peut démarrer les deux.

Setup ne modifie jamais les réglages de Codex ou de Claude Code ni les enregistrements de Toolport ; il se contente d'avertir (dans le guide affiché au lancement de Plumivox, dans `app-update.log`, et sous la forme `legacyPlugins` dans `app-update\setup-registration.json`).

## Utiliser Plumivox via Toolport

Vous pouvez enregistrer uniquement le serveur MCP dans Toolport. Plumivox ne modifie pas les enregistrements de Toolport ; ajoutez donc vous-même ce serveur stdio. N'utilisez pas un clone de développement ni un cache d'installation versionné.

- Nom : `plumivox`
- Commande : version Setup : `%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe` (développé ; `current` reste identique d'une mise à jour à l'autre ; ne copiez pas l'exécutable ailleurs, car une copie n'est jamais mise à jour). Version plugin : `<fetched root>/dist/plumivox.exe` (Windows) ou `<fetched root>/dist/plumivox` (macOS), où la racine est indiquée par `codex plugin marketplace list` pour `plumivox-local`
- Arguments : `--stdio`
- Répertoire de travail : votre répertoire personnel
- Délai d'expiration des requêtes : 300000 millisecondes (les lectures dans le navigateur peuvent prendre du temps)

Activez-le dans le profil Toolport utilisé par Codex, confirmez les 9 outils avec `toolport_search_tools` en utilisant `server="plumivox"`, appelez `list_accounts`, puis désactivez la connexion directe. Pour la version plugin, laissez le plugin activé pour sa skill de configuration et ajoutez ceci au `config.toml` de Codex, puis redémarrez Codex :

```toml
[plugins."plumivox@plumivox-local".mcp_servers.plumivox]
enabled = false
```

Pour mettre à jour la version plugin, désactivez d'abord `plumivox` dans Toolport afin que l'exécutable ne soit pas verrouillé, exécutez `codex plugin marketplace upgrade plumivox-local`, puis réactivez-le.

### Omettre l'enregistrement direct (version Setup)

Pour chaque client (Claude Code `~/.claude.json`, Codex `~/.codex/config.toml`), Setup omet l'enregistrement direct uniquement lorsque la passerelle Toolport est enregistrée et existe, et que le registre Toolport contient, dans les profils de cette passerelle, un serveur activé dont le nom de fichier de `command` (sans distinction de casse, sans `.exe`) est `plumivox` et qui se lance avec `--stdio`. Lorsque cela ne peut pas être déterminé, Setup enregistre directement. Setup ne rajoute jamais les clients que vous avez retirés ni les serveurs que vous avez désactivés dans Toolport, et ne supprime jamais les enregistrements directs : si vous avez ajouté Toolport plus tard, supprimez-les avec `codex mcp remove plumivox` et `claude mcp remove plumivox --scope user`.

Si ce serveur Toolport lance un exécutable différent de celui de ce Setup (un ancien `dist` de plugin, une copie, etc.), Setup omet quand même l'enregistrement direct, mais avertit dans le guide de lancement et dans `app-update.log`. Faites pointer la commande vers `%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe` ; l'avertissement disparaît au prochain démarrage. Pour Codex, c'est l'enregistrement direct qui supprime le MCP de l'ancien plugin ; donc, si Setup l'omet et que l'ancien plugin est toujours activé, Plumivox peut démarrer deux fois ; désactivez ou supprimez le plugin.

Définissez `mcp_registration` dans `app-update\app-update.json` du dossier de données :

| Valeur | Comportement |
|---|---|
| `auto` (par défaut) | Omet l'enregistrement lorsque Toolport fournit Plumivox. |
| `direct` | Enregistre toujours directement. |
| `off` | N'ajoute jamais d'enregistrement automatiquement ; la désinstallation les supprime toujours. |

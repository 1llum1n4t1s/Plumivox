# Options de ligne de commande

Les options de `plumivox.exe` (`plumivox` sous macOS). Sans option, un lancement depuis un terminal de l'installation avec Setup affiche le guide de prise en main ; sinon, le serveur MCP stdio s'exécute.

| Option | Rôle |
| --- | --- |
| `--stdio` | Exécute le serveur MCP stdio (utilisé par Claude Code et Codex) |
| `--setup [options]` | Enregistre un compte X de façon interactive (nom du réglage, compte par défaut, nom d'utilisateur X) |
| `--login [--account NAME]` | Ouvre Chrome avec le profil dédié du compte pour que vous vous connectiez à X à la main (attend que vous fermiez la fenêtre ; sous macOS, que vous quittiez Chrome avec Cmd+Q) |
| `--post-guard status` ou `clear [--account NAME \| --user NAME]` | Consulte et lève la pause de publication |
| `--rejection-log on [--days N] \| off \| status \| show \| clear` | Journal local limité dans le temps du texte de rejet de X, expurgé (désactivé par défaut) |
| `--update-apply` | Applique une mise à jour téléchargée lorsqu'aucun autre processus Plumivox n'est en cours (exécuté à l'ouverture de session) |
| `--uninstall-setup [--apply]` | Supprime les enregistrements de l'installation avec Setup (vérifiez d'abord le plan, puis ajoutez `--apply`) |
| `--version` | Affiche la version |
| `--help` | Affiche l'aide dans votre langue |

Options de `--setup` :

| Option | Rôle |
| --- | --- |
| `--check` | Vérifie localement les réglages, le dossier du profil et l'emplacement de Chrome. Chrome n'est pas démarré et il n'y a aucun accès réseau |
| `--login` / `--no-login` | Se connecter juste après l'ajout du compte, ou indiquer seulement comment faire (par défaut : demander) |
| `--settings-path <path>` | Utilise ce fichier de réglages (un chemin absolu sans liens ; le dossier d'installation de Setup est refusé) |
| `--account <name>` | Nom du réglage à ajouter (par défaut `main`) |
| `--default-account <name>` | Compte par défaut à enregistrer lors de l'ajout |
| `--set-default-account <name>` | Modifie uniquement le compte par défaut |

Codes de sortie : `--login` renvoie 0 (connecté en tant qu'utilisateur configuré), 1 (échec ou non connecté), 2 (arguments invalides), 3 (un autre compte, ou vérification impossible). `--post-guard clear` nécessite un terminal interactif où vous saisissez le nom affiché (ou `all`) : 0 succès, 1 erreur de stockage ou publication en cours, 2 arguments invalides, pas un terminal ou saisie différente. Un réglage dont le nom contient le nom d'utilisateur X est enregistré sous `<user>` et doit être levé avec `--user`. `plumivox --post-guard`, `--rejection-log` et le serveur MCP doivent partager `PLUMIVOX_STATE_DIR`. La langue d'affichage suit `PLUMIVOX_LANGUAGE`, puis votre système d'exploitation (neuf langues ; le texte des outils MCP reste en anglais).

Plumivox n'a plus les options du proxy géré (`--proxy-daemon`, `--relay-log`, `--prepare-key`, `--private-key-path`, `--api-key`) ; elles sont rejetées comme arguments inconnus.

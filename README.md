# Kaze (風)

Un petit samouraï en pixel art qui vit sur ton bureau. Il discute avec toi, lance tes minuteurs, surveille ton ordinateur et te fait respirer. L'IA tourne chez toi avec [Ollama](https://ollama.com) : rien ne part sur Internet.

Fonctionne sur **macOS** (11 ou plus récent, Apple Silicon et Intel), **Linux** et **Windows**.

## Installer

**macOS et Linux**, dans un terminal :

```sh
curl -fsSL https://raw.githubusercontent.com/Fischer86/ai-pet/main/install.sh | sh
```

**Windows**, dans PowerShell :

```powershell
irm https://raw.githubusercontent.com/Fischer86/ai-pet/main/install.ps1 | iex
```

Lance ensuite **Kaze** comme n'importe quelle application. Au premier démarrage, il te guide pour installer Ollama et télécharger son modèle (1,9 Go).

Relance la même commande pour mettre à jour. Pour désinstaller :

```sh
curl -fsSL https://raw.githubusercontent.com/Fischer86/ai-pet/main/install.sh | sh -s -- --uninstall
```

<details>
<summary>Installation manuelle sur Mac</summary>

Télécharge `kaze-macos-universal.zip` depuis la page Releases et glisse `Kaze.app` dans Applications. L'application n'est pas signée par un compte développeur Apple : si macOS la bloque, va dans Réglages Système → Confidentialité et sécurité → « Ouvrir quand même ». La commande ci-dessus évite cette étape.
</details>

## Utiliser

| Geste | Effet |
| --- | --- |
| Clic sur Kaze | Discuter |
| Clic droit | Menu |
| Glisser | Le déplacer |
| Clic sur sa plaque | Ouvrir le dojo |
| Échap | Fermer la bulle |

Parle-lui normalement : « mets un minuteur de 5 min pour le thé », « comment va mon ordinateur ? », « ouvre Firefox ». Ou tape `/` pour voir les commandes : `/timer 5m Thé`, `/pomo`, `/note`, `/sys`, `/vol +10`, `/find`, `/eveil`…

Le **dojo** est une vraie fenêtre avec la discussion en grand, la respiration guidée, des énigmes, les actions rapides, ta progression et les réglages.

## Sécurité

- Avant une action sensible, Kaze affiche exactement ce qu'il va faire et attend ton accord. Tu choisis dans les réglages ce qu'il peut faire seul.
- Les commandes de terminal demandent **toujours** ton accord.
- Conversations, notes et mémoire restent dans un dossier local, accessible depuis les réglages.

## Bon à savoir

- Le modèle par défaut est `qwen2.5:3b`. Tu peux en choisir un autre dans les réglages ; pour les actions, prends un modèle qui gère les outils.
- Sous Wayland, Kaze passe par XWayland, car Wayland ne laisse pas une fenêtre choisir sa place ni rester au premier plan.
- Certaines actions utilisent les outils du système : `playerctl` pour la musique et `wpctl` (PipeWire) pour le volume sous Linux.
- Sur Mac, la première capture d'écran demande l'autorisation « Enregistrement de l'écran ».

## Développer

Il faut [Rust](https://rustup.rs) 1.89 ou plus récent.

```sh
cargo run                # lancer
cargo test               # tester, interface comprise, sans écran ni Ollama
./install.sh --source    # compiler et installer ce dossier
cargo run -- --help      # options
```

`KAZE_DATA_DIR=/tmp/essai cargo run` utilise un autre dossier de données.

Pousser un tag `v*` publie une version avec les paquets des trois systèmes.

## Licence

Voir [LICENSE](LICENSE).

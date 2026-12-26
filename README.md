<a id="readme-top"></a>

<div align="center">

<pre>
───────────────────────────────────
  V  É  L  O   ·   C  A  M  P  I  N  G

</pre>

<img width="88" alt="Icône de Vélo Camping représentant une roue de vélo à flancs beiges abritant une tente sous les étoiles" src="assets/camping.svg" />

# ⛺ Vélo Camping

### *Tous les campings le long de votre trace GPX*

Chargez votre itinéraire vélo et obtenez les campings situés à ±5 km, classés du départ à l'arrivée, avec leurs numéros de téléphone prêts à exporter.<br/>

<br/>

<img width="100%" alt="Vélo Camping affichant l'itinéraire Loire à Vélo de Blois à Tours avec le couloir de 5 km, la liste des campings triés par kilomètre avec étoiles, dates d'ouverture et numéros de téléphone, et la fiche détaillée du camping sélectionné" src="screenshots/camping.png" />

<br/>

🎯 [L'idée](#-lidée) • ✨ [Fonctionnalités](#-fonctionnalités) • ⚡ [Installation](#-installation) • 🚀 [Prise en main](#-prise-en-main) • 🎨 [Bureau Linux](#-bureau-linux) • 💛 [Remerciements](#-remerciements) • 📜 [Licence](#-licence)

</div>

---

## 🎯 L'idée

Préparer ses étapes en voyage à vélo demande souvent de jongler entre une trace GPX, une carte et des annuaires pour trouver un terrain où planter sa tente. Vélo Camping rassemble tout dans une fenêtre : ouvrez votre `.gpx`, parcourez les campings dans l'ordre du trajet, vérifiez leurs dates d'ouverture et appelez ou exportez votre carnet d'étapes.

> **Uniquement de vrais campings.** Les gîtes, refuges, camps naturistes et auberges de jeunesse sont toujours exclus, ainsi que les aires réservées aux camping-cars (option réglable).

---

## ✨ Fonctionnalités

- 🗺️ **Carte interactive et couloir réglable.** Trace GPX contrastée, rayon de recherche ajustable de ±1 km à ±20 km (±5 km par défaut), tuiles OpenStreetMap en cache ou affichage vectoriel.
- 📞 **Téléphones et adresses complètes.** Combine OpenStreetMap (Overpass) et la base française DATAtourisme (synchronisée automatiquement et exploitable hors ligne en France), complétés par la Base Adresse Nationale.
- 🔎 **Filtres d'étape.** Filtrez par étoiles (non classé à 5★), date ou mois d'ouverture (avec masquage des campings fermés ou sans dates connues), présence d'un téléphone, campings municipaux ou recherche texte (`Ctrl+F`).
- 📤 **Export prêt pour le voyage.** Exportez votre sélection en CSV, waypoints GPX, Markdown ou JSON avec adresses, ouvertures et numéros, ou copiez la liste Markdown d'un raccourci (`Ctrl+Shift+C`).
- ⚡ **Application native légère.** Écrite en Rust avec GPUI : démarrage instantané, mise en cache locale des requêtes et des tuiles, sans navigateur embarqué.

<div align="right"><a href="#readme-top">↑ retour en haut</a></div>

---

## ⚡ Installation

### Sous Ubuntu (26.04 LTS et suivantes)

#### Paquet `.deb` (recommandé)

Téléchargez le paquet `velo-camping_*_amd64.deb` (ou `arm64.deb`) depuis la dernière [Release GitHub](https://github.com/314r/velo-camping/releases/latest), puis installez-le :

```bash
sudo apt install ./velo-camping_*_amd64.deb
```

**Vélo Camping** apparaît aussitôt dans le menu d'applications et peut ouvrir vos fichiers `.gpx`. Pour désinstaller : `sudo apt remove velo-camping`.

#### Ou compiler depuis les sources (Ubuntu 24.04 LTS / 26.04 LTS)

Installez les bibliothèques système et Rust (`rustup`), puis compilez et installez l'application :

```bash
sudo apt update
sudo apt install -y build-essential cmake curl git pkg-config \
  libfontconfig-dev libwayland-dev libx11-xcb-dev \
  libxkbcommon-x11-dev mesa-vulkan-drivers
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source "$HOME/.cargo/env"
git clone https://github.com/314r/velo-camping.git
cd velo-camping
./bin/install
```

La première compilation prend quelques minutes. `./bin/install` installe le binaire dans `~/.local/bin/camping` ainsi que l'icône et l'entrée de menu dans `~/.local/share/` : **Vélo Camping** apparaît aussitôt dans le menu d'applications et le dock Ubuntu (Wayland et X11) et peut ouvrir vos fichiers `.gpx`. Pour mettre à jour, lancez `git pull && ./bin/install`. Pour désinstaller sans toucher à vos réglages ni caches (`~/.config/camping`, `~/.local/share/camping`), supprimez `~/.local/bin/camping`, `~/.local/share/applications/camping.desktop` et `~/.local/share/icons/hicolor/scalable/apps/camping.svg`.

### Sous Arch Linux et Omarchy

```bash
sudo pacman -S --needed base-devel git
git clone https://github.com/314r/velo-camping.git
cd velo-camping
mise install
mise exec -- ./bin/install
```

<div align="right"><a href="#readme-top">↑ retour en haut</a></div>

---

## 🚀 Prise en main

1. **Ouvrez une trace GPX** avec `Ctrl+O`, le bouton **Open GPX**, en glissant un fichier `.gpx` dans la fenêtre ou en passant son chemin en argument (`camping trace.gpx`).
2. **Affinez la recherche** depuis la barre de filtres (étoiles, date d'ouverture au format `JJ/MM`, téléphone, campings municipaux) ou changez le rayon (±2 km à ±15 km) en haut à droite.
3. **Naviguez sur le trajet** avec `Alt+↑` et `Alt+↓`, cliquez un marqueur sur la carte, puis copiez le numéro avec `Ctrl+C` ou exportez toute la liste avec `Ctrl+E`.
4. **Ouvrez les réglages** (`Ctrl+,` ou l'engrenage en bas à gauche) pour ajuster le thème, la taille du texte, le fond de carte ou la synchronisation DATAtourisme.

<details>
<summary>⌨️ Raccourcis clavier</summary>

<br/>

| Raccourci | Action |
|---|---|
| `Ctrl+O` | Ouvrir un fichier GPX |
| `Ctrl+F` | Filtrer les campings par texte |
| `Alt+↑` / `Alt+↓` | Camping précédent / suivant |
| `Ctrl+C` | Copier le numéro de téléphone sélectionné |
| `Ctrl+Shift+C` | Copier la liste Markdown (avec téléphones) |
| `Ctrl+E` | Exporter la sélection |
| `Ctrl+R` | Rafraîchir la requête Overpass |
| `Ctrl+L` | Recentrer la carte sur la trace |
| `Échap` | Fermer la recherche ou la fenêtre active |
| `Ctrl+,` | Ouvrir les réglages |
| `Ctrl++`, `Ctrl+-`, `Ctrl+0` | Agrandir, réduire ou réinitialiser le texte |
| `F1` | Afficher les raccourcis |
| `Ctrl+Q` | Quitter |

</details>

<div align="right"><a href="#readme-top">↑ retour en haut</a></div>

---

## 🎨 Bureau Linux

Sous Ubuntu et GNOME, Vélo Camping suit en direct l'apparence Claire ou Sombre du système ainsi que la taille du texte d'accessibilité, et affiche des boutons de fenêtre adaptés sous Wayland. Sous [Omarchy](https://omarchy.org), l'application adopte en direct votre palette, votre police monospace, la transparence et l'arrondi Hyprland. Des thèmes Clair (Flexoki) et Sombre (Tokyo Night) fixes restent disponibles dans les réglages.

<div align="right"><a href="#readme-top">↑ retour en haut</a></div>

---

## 💛 Remerciements

- **[GPUI](https://www.gpui.rs)** par [Zed Industries](https://zed.dev) pour le moteur d'interface graphique en Rust.
- **[OpenStreetMap](https://www.openstreetmap.org/copyright)** (ODbL), **[Overpass API](https://overpass-api.de)**, **[DATAtourisme](https://www.datatourisme.fr)** (Licence Ouverte 2.0) et la **[Base Adresse Nationale](https://adresse.data.gouv.fr)** pour les données ouvertes et les tuiles cartographiques.
- **[RandoCamping](https://randocamping.touteslatitudes.fr)** pour l'inspiration initiale.
- **[Omarchy](https://omarchy.org)** et **[gpui-omarchy](https://github.com/huacnlee/gpui-omarchy)** par Jason Lee (chargeur de thème, arrondis et surveillance de dossiers).
- **[Flexoki](https://stephango.com/flexoki)** par Steph Ango et **[Tokyo Night](https://github.com/tokyo-night/tokyo-night-vscode-theme)** par Enkia pour les palettes Claire et Sombre.
- **[Lucide](https://lucide.dev)** (avec les icônes issues de [Feather](https://feathericons.com) par Cole Bemis) pour les icônes de l'interface, et **[Flea](https://github.com/thisisgm/flea)** par GM pour le script `tools/third-party-licenses`.

<div align="right"><a href="#readme-top">↑ retour en haut</a></div>

---

## 📜 Licence

[MIT](LICENSE) © 2026 Pierre Svaert ([314r](https://github.com/314r)). Les dépendances tierces et leurs licences sont recensées dans [THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt). Le chargeur de thème et la surveillance de dossiers (`src/theme.rs`, `src/watch.rs`) sont adaptés de gpui-omarchy, les icônes de `src/assets.rs` proviennent de Lucide (notices dans [LICENSES](LICENSES)), et `tools/third-party-licenses` est adapté de Flea. Les données cartographiques et campings restent soumises aux licences OpenStreetMap (ODbL) et DATAtourisme (Licence Ouverte 2.0).

---

<div align="center">

🚲 ⛺ 🚲

### 💛 Fait pour préparer vos étapes à vélo.

</div>

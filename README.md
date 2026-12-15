<div align="center">

<img src=".github/orbis.png" alt="Orbis" width="160">

# Orbis

**A local voice assistant for macOS. Wake word, speech recognition, language model and speech synthesis stay on your machine.**

[![License: MIT](https://img.shields.io/badge/License-MIT-green.svg)](LICENSE)
![macOS 27+](https://img.shields.io/badge/macOS-27%2B-000000?logo=apple)
![Python 3.12](https://img.shields.io/badge/Python-3.12-3776AB?logo=python&logoColor=white)
![ESP32-S3 companion](https://img.shields.io/badge/ESP32--S3-companion-E7352C)
[![CI](https://github.com/infinition/orbis/actions/workflows/ci.yml/badge.svg)](https://github.com/infinition/orbis/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/infinition/orbis?include_prereleases)](https://github.com/infinition/orbis/releases)

<img src="docs/screenshots/companion-active.jpg" alt="Orbis ESP32-S3 companion listening" width="190">
<img src="docs/screenshots/companion-listening.jpg" alt="Orbis ESP32-S3 companion idle" width="190">
<img src="docs/screenshots/companion-sleep.jpg" alt="Orbis ESP32-S3 companion sleeping" width="190">

**Orbis on the ESP32-S3 companion**

[English](#english) | [Français](#francais)

</div>

---

<a name="english"></a>

## English

Orbis is a browser interface backed by a small FastAPI server. Say its name,
ask a question out loud, and it answers with a voice. The wake detector, the
speech recognizer and the default language model all run on the Mac. No audio
leaves the machine. When a cloud provider is selected, only the transcribed
text is sent.

The character on the left is part of the interface, not a video. It blinks,
looks around, breathes, sleeps when idle and moves its mouth only while Orbis
speaks.

An optional ESP32-S3 companion gives Orbis a small desk screen. It shows the
same animated character, listens through its microphone, speaks through its
speaker and connects to the same local server over Wi-Fi. Everything still
runs on the Mac.

<div align="center">
<img src="docs/screenshot.png" alt="Orbis listening in the browser" width="900">
</div>

<p align="center"><i>The browser interface, served from the local FastAPI process.</i></p>

### What it does

| Area | Detail |
| --- | --- |
| Wake word | A local ONNX classifier detects "Orbis" and close pronunciations. The acoustic hit is confirmed by speech recognition before a reply. |
| Conversation | Push to talk, continuous listening, follow-up without repeating the name, and voice interruption while Orbis speaks. |
| Recognition | Apple SpeechAnalyzer through a small Swift helper, streamed over a binary protocol. |
| Language model | Gemma 4 E4B 4-bit through MLX by default. DeepSeek or any OpenAI compatible endpoint can be selected. |
| Synthesis | Apple `say` by default. Piper, Kokoro, Supertonic and Voicebox profiles are discovered when installed. |
| Interface | French and English, responsive layout, installable PWA, strict CSP, no inline script or style. |
| Companion | Optional Waveshare ESP32-S3-Touch-AMOLED-2.06 device with the animated orb, live transcripts, touch wake, speaker and microphone over Wi-Fi. |
| Privacy | No telemetry. Settings, logs, temporary audio and voices live under `data/`, which is ignored by git. |

### How a voice turn works

```text
Browser microphone
  16 kHz mono PCM, 20 ms frames
        |
        v
FastAPI WebSocket
  wake detector (ONNX) -> Apple SpeechAnalyzer (Swift)
        |
        v
  Gemma through MLX, or DeepSeek
        |
        v
  Piper, Kokoro, Apple say, Supertonic or Voicebox
        |
        v
Browser audio player, character speaks
```

The follow-up window opens when the browser reports that playback has ended,
not when text generation ends. A long answer therefore cannot consume the
window before the question at its end is heard.

The ESP32-S3 companion uses the same WebSocket protocol, so a conversation
works the same way from the browser or from the device.

### Requirements

- macOS 27 or newer, with Xcode Command Line Tools. The speech helper links
  against the SpeechAnalyzer framework and is built for the installed SDK.
- Python 3.12 and [uv](https://docs.astral.sh/uv/).
- Apple silicon for the local Gemma model through MLX. On Intel Macs, use
  DeepSeek or another OpenAI compatible endpoint.
- About 6 GB of free disk space for the default Gemma model and the optional
  voices.
- Microphone and speech recognition permissions, granted on first use.
- Optional companion: a Waveshare ESP32-S3-Touch-AMOLED-2.06 board and a USB-C
  data cable. Building its firmware also needs the Espressif Rust toolchain,
  see [ESP32-S3 companion](#esp32-s3-companion).
- Windows and Linux are not supported for the voice pipeline. SpeechAnalyzer
  and the Swift helper are macOS-only. A `.cmd` launcher would start the server
  without working recognition, so the project does not ship one.

### Quick start

```sh
git clone https://github.com/infinition/orbis.git
cd orbis
./scripts/start.sh
```

The script installs the Python dependencies, builds the Swift helper when it is
missing or older than its source, starts the server and opens
<http://127.0.0.1:8765>. `ORBIS_NO_BROWSER=1` disables the browser. `ORBIS_HOST`
and `ORBIS_PORT` change the bind address.

The same steps can be run separately:

```sh
uv sync --extra dev
./native/build.sh
./scripts/dev.sh
```

`scripts/run.sh` starts the server without the reload watcher.

To use the ESP32-S3 companion on the local network, bind the server to all
interfaces: `ORBIS_HOST=0.0.0.0 ./scripts/start.sh`. The browser still opens on
<http://127.0.0.1:8765>; the companion connects to the Mac LAN address on port
8765.

The first voice turn downloads the default Gemma model through `mlx-lm`. Later
turns reuse the local copy. If the download is not wanted, open Settings,
choose DeepSeek and paste an API key, or point `ORBIS_LLM_BASE_URL` at an
existing OpenAI compatible server.

The native helper is installed in
`~/Library/Application Support/Orbis/bin/OrbisSpeech.app`. Rebuild it with
`./native/build.sh` after changing `native/speech-helper.swift`.

### ESP32-S3 companion

<div align="center">
<img src="docs/screenshots/companion-fb-active.png" alt="Orbis ESP32 active listening" width="180">
<img src="docs/screenshots/companion-fb-speaking.png" alt="Orbis ESP32 speaking" width="180">
<img src="docs/screenshots/companion-fb-sleep.png" alt="Orbis ESP32 sleeping" width="180">
</div>

<p align="center"><i>410x502 AMOLED framebuffer captures: active listening, speaking with live transcript, and sleep mode.</i></p>

<div align="center">
<img src="docs/screenshots/companion-active.jpg" alt="Companion listening actively" width="230">
<img src="docs/screenshots/companion-listening.jpg" alt="Companion listening passively" width="230">
<img src="docs/screenshots/companion-sleep.jpg" alt="Companion sleeping" width="230">
</div>

<p align="center"><i>Waveshare ESP32-S3-Touch-AMOLED-2.06 hardware photos: active listening, passive listening and sleep.</i></p>

The companion firmware lives in `companion/`. It targets the Waveshare
ESP32-S3-Touch-AMOLED-2.06 board: 410 x 502 CO5300 AMOLED panel, ES8311
speaker codec, ES7210 microphone codec, FT3168 touch controller and 8 MB PSRAM.
The device shows the animated orb and both live transcripts, wakes on a touch
of the orb or the BOOT button, and streams microphone and speaker audio over
Wi-Fi to the Orbis server. The orb is green while actively listening, orange
for passive listening and idle. After 30 seconds without activity it dims and
slows the orb to 1 Hz, then switches the panel off one minute later. The two
header buttons mute the speaker (text only) and the microphone.

The server and the board must share the same Wi-Fi network, and the server
must listen on the LAN:

```sh
ORBIS_HOST=0.0.0.0 ./scripts/start.sh
```

Install the Espressif Rust toolchain once, then flash the board:

```sh
cargo install espup cargo-espflash
espup install
source ~/export-esp.sh
./companion/flash.sh
```

Connect the board with a USB-C data cable before running the script. It asks
for the Wi-Fi SSID, hides the password while you type it, proposes the Mac LAN
IPv4 address, the server port, the firmware language (`fr` or `en`), the wake
mode and the detected serial port, then builds and flashes the firmware. The
last question confirms the flash before the board restarts.

The Wi-Fi credentials are only passed as build-time variables to the compiler.
They are not written to a file or to the shell history, and the script never
echoes the password. They are compiled into the firmware image, so do not
share a binary built with your network credentials. Flashing again with new
credentials rebuilds the firmware.

To build without flashing:

```sh
source ~/export-esp.sh
cd companion
cargo build --release
```

The serial port is usually `/dev/cu.usbmodem*` on macOS. The server must be
reachable on port 8765 from the board network; allow it in the macOS firewall
if prompted.

#### Multi-boot alongside other firmwares with Omni

If you also use your Waveshare ESP32-S3-Touch-AMOLED-2.06 as a smartwatch or
want to switch between firmwares without reflashing from a computer, you can
export the compiled companion binary (`espflash save-image --chip esp32s3 target/xtensa-esp32s3-none-elf/release/orbis-companion ORBIS.bin`)
and launch it directly from the microSD card alongside [**waveshare-watch-rs**](https://github.com/infinition/waveshare-watch-rs)
using [**Omni**](https://github.com/infinition/omni) (32 MB tiered instant-boot launcher + macOS & Web studios).

<div align="center">
<a href="https://github.com/infinition/omni"><img src="https://raw.githubusercontent.com/infinition/omni/main/docs/screenshots/esp_app_deck.png" alt="Omni App Deck" width="145"></a>
<a href="https://github.com/infinition/omni"><img src="https://raw.githubusercontent.com/infinition/omni/main/docs/screenshots/esp_flash_slots.png" alt="Omni 32 MB flash slots" width="145"></a>
<a href="https://github.com/infinition/omni"><img src="https://raw.githubusercontent.com/infinition/omni/main/docs/screenshots/omni_studio_apps.png" alt="Omni Studio for macOS" width="320"></a>
</div>

### Voices

Apple voices work without any download. The other engines appear in Settings
when their files are present:

| Engine | Location |
| --- | --- |
| Piper | `data/voices/piper/*.onnx` with the matching `*.onnx.json` |
| Kokoro | `data/voices/kokoro/kokoro-v1.0.onnx` and `voices-v1.0.bin` |
| Supertonic | `~/.cache/supertonic3`, enabled with `uv sync --extra supertonic` |
| Voicebox | A local Voicebox service on `http://127.0.0.1:17493` |

Piper works well for French with `fr_FR-siwis-medium` and
`fr_FR-tom-medium`. Kokoro exposes `ff_siwis`.

The French Piper voices and the Kokoro model can be downloaded with:

```sh
./scripts/download_voices.sh
```

Use `--piper` or `--kokoro` to fetch one engine only, and `--force` to
replace existing files. Restart the server afterwards so the new voices appear
in Settings.

### Configuration

Settings are edited in the interface and stored in `data/settings.json`. The
file is written with mode `0600`. The DeepSeek key is never returned by the
settings API: the page only learns whether a key is set.

Useful environment variables:

| Variable | Default | Role |
| --- | --- | --- |
| `ORBIS_HOST` | `127.0.0.1` | Server bind address |
| `ORBIS_PORT` | `8765` | Server port |
| `ORBIS_LANGUAGE` | `fr` | Interface language, `fr` or `en` |
| `ORBIS_STT_LOCALE` | `fr-FR` | Speech recognition locale |
| `ORBIS_LLM_PROVIDER` | `local` | `local` or `deepseek` |
| `ORBIS_LLM_MODEL` | `mlx-community/gemma-4-e4b-it-4bit` | MLX model identifier |
| `ORBIS_LLM_BASE_URL` | empty | Existing OpenAI compatible endpoint |
| `ORBIS_LLM_PORT` | `8080` | Managed `mlx_lm.server` port |
| `ORBIS_DEEPSEEK_API_KEY` | empty | DeepSeek key, instead of the settings file |
| `ORBIS_TTS_ENGINE` | `apple` | Default synthesis engine |
| `ORBIS_TTS_VOICE` | empty | Default voice identifier |
| `ORBIS_SPEECH_HELPER` | auto | Path to the native speech helper |
| `ORBIS_VOICEBOX_URL` | `http://127.0.0.1:17493` | Voicebox service |
| `ORBIS_SUPERTONIC_DIR` | `~/.cache/supertonic3` | Supertonic model directory |

### Development

```sh
uv run pytest
uv run ruff check backend tests scripts tools/wake
./scripts/check_style.sh
```

The JavaScript is native modules, with no build step:

```sh
for file in $(git ls-files 'web/js/*.js'); do node --check "$file"; done
```

The wake model has its own training pipeline and corpus notes in
[`tools/wake/README.md`](tools/wake/README.md). It uses openWakeWord feature
models and a classifier trained locally on synthesized French voices.

### Limitations

- The speech helper currently targets macOS 27 and newer. The browser page is
  portable, but recognition depends on this helper.
- The wake classifier is trained on synthetic voices. Recall drops on a voice
  far from the corpus, and false triggers depend on ambient noise. Speech
  recognition confirms every acoustic hit before Orbis answers.
- Local Gemma needs Apple silicon. Cloud providers remain optional and
  explicit.
- Piper and Kokoro French coverage is limited to the voices listed above.
- The ESP32-S3 companion needs Wi-Fi and a reachable Orbis server on the same
  network. All recognition, wake detection and language model work stays on
  the Mac.

### License

Orbis is released under the MIT license. See [LICENSE](LICENSE).

The openWakeWord feature models are copyright 2022 David Scripka and are
distributed under Apache 2.0. See
[`backend/orbis/models/wake/NOTICE`](backend/orbis/models/wake/NOTICE) and
[`LICENSE-APACHE-2.0`](backend/orbis/models/wake/LICENSE-APACHE-2.0).

Orbis is an independent project. It is not affiliated with or endorsed by
Apple, Espressif, Waveshare or the other hardware and software vendors
mentioned.

---

<a name="francais"></a>

## Français

Orbis est une interface web servie par un petit serveur FastAPI. On prononce son
nom, on pose une question à voix haute, et il répond avec une voix. Le détecteur
de mot d'éveil, la reconnaissance vocale et le modèle de langage par défaut
tournent sur le Mac. Aucun audio ne quitte la machine. Quand un fournisseur
distant est choisi, seul le texte transcrit lui est envoyé.

Le personnage à gauche fait partie de l'interface. Il cligne des yeux, regarde
autour de lui, respire, s'endort quand rien ne se passe et ne bouge la bouche
que pendant qu'Orbis parle.

Un compagnon ESP32-S3 optionnel donne à Orbis un petit écran de bureau. Il
affiche le même personnage animé, écoute par son microphone, parle par son
haut-parleur et se connecte au même serveur local en Wi-Fi. Tout continue de
tourner sur le Mac.

### Ce qu'il fait

| Domaine | Détail |
| --- | --- |
| Mot d'éveil | Un classifieur ONNX local détecte « Orbis » et les prononciations proches. La reconnaissance vocale confirme le réveil avant la réponse. |
| Conversation | Appui pour parler, écoute continue, relance sans répéter le nom et interruption vocale pendant la réponse. |
| Reconnaissance | Apple SpeechAnalyzer par un petit helper Swift, en flux binaire. |
| Modèle de langage | Gemma 4 E4B 4 bits via MLX par défaut. DeepSeek ou un autre point d'accès compatible OpenAI reste possible. |
| Synthèse | Voix Apple par défaut. Piper, Kokoro, Supertonic et les profils Voicebox apparaissent quand ils sont installés. |
| Interface | Français et anglais, mise en page adaptative, PWA installable, CSP stricte, sans script ni style en ligne. |
| Compagnon | Carte optionnelle Waveshare ESP32-S3-Touch-AMOLED-2.06 avec l'orbe animé, les transcriptions en direct, le réveil au toucher, le haut-parleur et le microphone en Wi-Fi. |
| Vie privée | Aucune télémétrie. Réglages, journaux, audio temporaire et voix restent dans `data/`, ignoré par git. |

### Déroulé d'un tour vocal

Le navigateur envoie le micro en PCM mono 16 kHz par trames de 20 ms. Le
serveur détecte le mot d'éveil, transcrit avec SpeechAnalyzer, interroge Gemma
ou DeepSeek, synthétise la réponse puis la renvoie au navigateur.

La fenêtre de relance s'ouvre quand le navigateur signale la fin de la lecture,
pas à la fin de la génération. Une réponse longue ne consomme donc pas la
fenêtre avant que la question finale soit entendue.

Le compagnon ESP32-S3 utilise le même protocole WebSocket, donc une
conversation se déroule de la même façon depuis le navigateur ou depuis la
carte.

### Prérequis

- macOS 27 ou plus récent, avec les outils de ligne de commande Xcode. Le helper
  vocal utilise le cadre SpeechAnalyzer et se compile avec le SDK installé.
- Python 3.12 et [uv](https://docs.astral.sh/uv/).
- Une puce Apple silicon pour Gemma en local via MLX. Sur Intel, utiliser
  DeepSeek ou un autre point d'accès compatible OpenAI.
- Environ 6 Go d'espace libre pour le modèle Gemma par défaut et les voix
  optionnelles.
- Les autorisations microphone et reconnaissance vocale, demandées au premier
  usage.
- Compagnon optionnel : une carte Waveshare ESP32-S3-Touch-AMOLED-2.06 et un
  câble USB-C de données. Compiler son firmware demande aussi la toolchain
  Rust d'Espressif, voir [Compagnon ESP32-S3](#compagnon-esp32-s3).
- Windows et Linux ne sont pas pris en charge pour le pipeline vocal.
  SpeechAnalyzer et le helper Swift sont propres à macOS. Un lanceur `.cmd`
  démarrerait le serveur sans reconnaissance fonctionnelle, donc le projet
  n'en fournit pas.

### Démarrage rapide

```sh
git clone https://github.com/infinition/orbis.git
cd orbis
./scripts/start.sh
```

Le script installe les dépendances Python, compile le helper Swift s'il manque
ou s'il est plus ancien que sa source, démarre le serveur et ouvre
<http://127.0.0.1:8765>. `ORBIS_NO_BROWSER=1` désactive le navigateur.
`ORBIS_HOST` et `ORBIS_PORT` changent l'adresse d'écoute.

Les mêmes étapes peuvent être lancées séparément :

```sh
uv sync --extra dev
./native/build.sh
./scripts/dev.sh
```

`scripts/run.sh` lance le serveur sans rechargement automatique.

Pour utiliser le compagnon ESP32-S3 sur le réseau local, écouter sur toutes les
interfaces : `ORBIS_HOST=0.0.0.0 ./scripts/start.sh`. Le navigateur s'ouvre
toujours sur <http://127.0.0.1:8765> ; le compagnon se connecte à l'adresse
LAN du Mac sur le port 8765.

Le premier tour vocal télécharge le modèle Gemma par défaut avec `mlx-lm`. Les
tours suivants réutilisent la copie locale. Pour éviter le téléchargement,
ouvrir les réglages, choisir DeepSeek et coller une clé, ou pointer
`ORBIS_LLM_BASE_URL` vers un serveur compatible OpenAI déjà lancé.

Le helper natif est installé dans
`~/Library/Application Support/Orbis/bin/OrbisSpeech.app`. Le reconstruire avec
`./native/build.sh` après une modification de `native/speech-helper.swift`.

### Compagnon ESP32-S3

<div align="center">
<img src="docs/screenshots/companion-active.jpg" alt="Compagnon en écoute active" width="250">
<img src="docs/screenshots/companion-listening.jpg" alt="Compagnon en écoute passive" width="250">
<img src="docs/screenshots/companion-sleep.jpg" alt="Compagnon en veille" width="250">
</div>

<p align="center"><i>Waveshare ESP32-S3-Touch-AMOLED-2.06 : écoute active, écoute passive et veille.</i></p>

Le firmware du compagnon se trouve dans `companion/`. Il cible la carte
Waveshare ESP32-S3-Touch-AMOLED-2.06 : écran AMOLED CO5300 410 x 502, codec
haut-parleur ES8311, codec microphone ES7210, contrôleur tactile FT3168 et
8 Mo de PSRAM. La carte affiche l'orbe animé et les deux transcriptions en
direct, se réveille au toucher de l'orbe ou du bouton BOOT, et transmet l'audio
du microphone et du haut-parleur en Wi-Fi au serveur Orbis. L'orbe est vert en
écoute active, orange en écoute passive et au repos. Après 30 secondes sans
activité, il s'assombrit et ralentit à 1 Hz, puis l'écran s'éteint une minute
plus tard. Les deux boutons d'en-tête coupent le haut-parleur (texte seul) et
le microphone.

Le serveur et la carte doivent partager le même réseau Wi-Fi, et le serveur
doit écouter sur le LAN :

```sh
ORBIS_HOST=0.0.0.0 ./scripts/start.sh
```

Installer la toolchain Rust d'Espressif une fois, puis flasher la carte :

```sh
cargo install espup cargo-espflash
espup install
source ~/export-esp.sh
./companion/flash.sh
```

Brancher la carte avec un câble USB-C de données avant de lancer le script.
Il demande le SSID Wi-Fi, masque le mot de passe pendant la saisie, propose
l'adresse IPv4 LAN du Mac, le port du serveur, la langue du firmware (`fr` ou
`en`), le mode de réveil et le port série détecté, puis compile et flashe le
firmware. La dernière question confirme le flash avant le redémarrage de la
carte.

Les identifiants Wi-Fi sont uniquement passés comme variables de compilation.
Ils ne sont écrits ni dans un fichier ni dans l'historique du shell, et le
script n'affiche jamais le mot de passe. Ils sont compilés dans l'image du
firmware : ne pas partager un binaire compilé avec ses identifiants réseau.
Un nouveau flash avec d'autres identifiants recompile le firmware.

Pour compiler sans flasher :

```sh
source ~/export-esp.sh
cd companion
cargo build --release
```

Le port série est en général `/dev/cu.usbmodem*` sur macOS. Le serveur doit
être joignable sur le port 8765 depuis le réseau de la carte ; autoriser
l'accès dans le pare-feu macOS si demandé.

#### Multi-boot avec d'autres firmwares via Omni

Si vous utilisez aussi la Waveshare ESP32-S3-Touch-AMOLED-2.06 comme montre ou
souhaitez alterner entre plusieurs firmwares sans reflasher depuis un PC, vous
pouvez exporter le binaire compilé (`espflash save-image --chip esp32s3 target/xtensa-esp32s3-none-elf/release/orbis-companion ORBIS.bin`)
et le lancer directement depuis la carte microSD aux côtés de [**waveshare-watch-rs**](https://github.com/infinition/waveshare-watch-rs)
avec [**Omni**](https://github.com/infinition/omni) (lanceur multi-firmwares 32 Mo + studios macOS et Web).

<div align="center">
<a href="https://github.com/infinition/omni"><img src="https://raw.githubusercontent.com/infinition/omni/main/docs/screenshots/esp_app_deck.png" alt="Omni App Deck" width="145"></a>
<a href="https://github.com/infinition/omni"><img src="https://raw.githubusercontent.com/infinition/omni/main/docs/screenshots/esp_flash_slots.png" alt="Omni slots flash 32 Mo" width="145"></a>
<a href="https://github.com/infinition/omni"><img src="https://raw.githubusercontent.com/infinition/omni/main/docs/screenshots/omni_studio_apps.png" alt="Omni Studio pour macOS" width="320"></a>
</div>

### Voix

Les voix Apple fonctionnent sans téléchargement. Les autres moteurs
apparaissent dans les réglages quand leurs fichiers sont présents :

| Moteur | Emplacement |
| --- | --- |
| Piper | `data/voices/piper/*.onnx` avec le fichier `*.onnx.json` correspondant |
| Kokoro | `data/voices/kokoro/kokoro-v1.0.onnx` et `voices-v1.0.bin` |
| Supertonic | `~/.cache/supertonic3`, activé avec `uv sync --extra supertonic` |
| Voicebox | Un service Voicebox local sur `http://127.0.0.1:17493` |

Pour le français, Piper fonctionne bien avec `fr_FR-siwis-medium` et
`fr_FR-tom-medium`. Kokoro expose `ff_siwis`.

Les voix Piper françaises et le modèle Kokoro se téléchargent avec :

```sh
./scripts/download_voices.sh
```

Utiliser `--piper` ou `--kokoro` pour ne récupérer qu'un moteur, et `--force`
pour remplacer les fichiers existants. Relancer ensuite le serveur pour voir
les nouvelles voix dans les réglages.

### Configuration

Les réglages s'éditent dans l'interface et sont enregistrés dans
`data/settings.json`, avec le mode `0600`. La clé DeepSeek n'est jamais renvoyée
par l'API de réglages : la page apprend seulement si une clé est présente.

Variables d'environnement utiles :

| Variable | Valeur par défaut | Rôle |
| --- | --- | --- |
| `ORBIS_HOST` | `127.0.0.1` | Adresse d'écoute du serveur |
| `ORBIS_PORT` | `8765` | Port du serveur |
| `ORBIS_LANGUAGE` | `fr` | Langue de l'interface, `fr` ou `en` |
| `ORBIS_STT_LOCALE` | `fr-FR` | Locale de reconnaissance vocale |
| `ORBIS_LLM_PROVIDER` | `local` | `local` ou `deepseek` |
| `ORBIS_LLM_MODEL` | `mlx-community/gemma-4-e4b-it-4bit` | Identifiant du modèle MLX |
| `ORBIS_LLM_BASE_URL` | vide | Point d'accès compatible OpenAI déjà lancé |
| `ORBIS_LLM_PORT` | `8080` | Port du serveur `mlx_lm.server` géré |
| `ORBIS_DEEPSEEK_API_KEY` | vide | Clé DeepSeek, au lieu du fichier de réglages |
| `ORBIS_TTS_ENGINE` | `apple` | Moteur de synthèse par défaut |
| `ORBIS_TTS_VOICE` | vide | Identifiant de voix par défaut |
| `ORBIS_SPEECH_HELPER` | auto | Chemin du helper vocal natif |
| `ORBIS_VOICEBOX_URL` | `http://127.0.0.1:17493` | Service Voicebox |
| `ORBIS_SUPERTONIC_DIR` | `~/.cache/supertonic3` | Dossier des modèles Supertonic |

### Développement

```sh
uv run pytest
uv run ruff check backend tests scripts tools/wake
./scripts/check_style.sh
```

Le JavaScript utilise des modules natifs, sans étape de compilation :

```sh
for file in $(git ls-files 'web/js/*.js'); do node --check "$file"; done
```

Le mot d'éveil possède son propre pipeline d'entraînement et ses notes de
corpus dans [`tools/wake/README.md`](tools/wake/README.md). Il utilise les
modèles de traits openWakeWord et un classifieur entraîné localement sur des
voix françaises synthétisées.

### Limites

- Le helper vocal cible macOS 27 et plus récent. La page web est portable, mais
  la reconnaissance dépend de ce helper.
- Le classifieur de mot d'éveil est entraîné sur des voix synthétiques. Le
  rappel baisse sur une voix éloignée du corpus, et les faux réveils dépendent
  du bruit ambiant. La reconnaissance vocale confirme chaque réveil acoustique
  avant la réponse.
- Gemma local demande une puce Apple silicon. Les fournisseurs distants restent
  optionnels et explicites.
- La couverture française de Piper et Kokoro se limite aux voix citées plus
  haut.
- Le compagnon ESP32-S3 demande le Wi-Fi et un serveur Orbis joignable sur le
  même réseau. Toute la reconnaissance, la détection du mot d'éveil et le
  modèle de langage restent sur le Mac.

### Licence

Orbis est distribué sous licence MIT. Voir [LICENSE](LICENSE).

Les modèles de traits openWakeWord sont copyright 2022 David Scripka et
distribués sous Apache 2.0. Voir
[`backend/orbis/models/wake/NOTICE`](backend/orbis/models/wake/NOTICE) et
[`LICENSE-APACHE-2.0`](backend/orbis/models/wake/LICENSE-APACHE-2.0).

Orbis est un projet indépendant. Il n'est affilié ni approuvé par Apple,
Espressif, Waveshare ou les autres fabricants et éditeurs mentionnés.

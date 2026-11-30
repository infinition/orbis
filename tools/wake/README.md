# Mot d'éveil local

Pipeline qui produit `backend/orbis/models/wake/orbis_wake.onnx`, le
classifieur qui détecte le nom « Orbis » sur l'appareil.

Le corpus couvre le nom seul, les variantes prononcées et écrites proches
(Orbiss, Orbice, Orbisse, Orby, Aubis, Hors bis) et quelques commandes qui
suivent le nom. Les négatifs incluent les mots de la famille « orbite » et des
phrases courantes. Le détecteur utilise les modèles publics de traits
openWakeWord (melspectrogramme et embeddings audio). Seul le classifieur final
est entraîné ici, sur des voix françaises synthétisées localement. Aucun audio
de l'utilisateur n'est collecté ni envoyé sur un service.

## Prérequis

- Python 3.12.
- Les voix Piper `fr_FR-tom-medium` et `fr_FR-siwis-medium` dans
  `data/voices/piper/` (écrasable avec `ORBIS_PIPER_DIR`).
- macOS pour `say`, utilisé pour varier les voix et les débits.
- Environ 1 Go d'espace disque pour les traits publics et le corpus.

## Installation

Les dépendances d'entraînement sont séparées de celles de l'application.

```sh
uv venv .venv-train --python 3.12
uv pip install --python .venv-train/bin/python -r tools/wake/requirements.txt
```

## Entraînement

1. Télécharger les traits publics openWakeWord (ACAV100M et jeu de
   validation). Seule la tête du fichier ACAV est récupérée par requête HTTP
   Range.

```sh
.venv-train/bin/python tools/wake/download_features.py
```

2. Générer le corpus français avec Piper et `say`.

```sh
.venv-train/bin/python tools/wake/synth_data.py
```

3. Entraîner le classifieur et exporter l'ONNX. L'entraînement enchaîne une
   première phase, un minage des faux positifs sur ACAV, puis une seconde
   phase. Le seuil est choisi sur le jeu de validation public.

```sh
.venv-train/bin/python tools/wake/train_kws.py --acav 120000
```

4. Copier les deux fichiers produits dans l'application.

```sh
cp tools/wake/out/orbis_wake.onnx tools/wake/out/orbis_wake.json \
  backend/orbis/models/wake/
```

5. Vérifier le modèle installé avec le détecteur réel de l'application.

```sh
.venv-train/bin/python tools/wake/check_runtime.py
```

## Fichiers produits

- `tools/wake/data/` : corpus WAV et manifeste.
- `tools/wake/features/` : traits publics téléchargés.
- `tools/wake/out/` : poids PyTorch, modèle ONNX et métadonnées.

Ces dossiers sont ignorés par git. Seuls le modèle installé et sa notice sont
versionnés.

## Limites

Le modèle est entraîné sur des voix synthétiques. Le rappel baisse sur une
voix très éloignée du corpus, et le taux de faux réveils dépend du bruit
ambiant. L'application confirme chaque réveil acoustique par une
reconnaissance vocale avant de répondre, ce qui limite les réponses
involontaires.

Les modèles de traits viennent du projet openWakeWord de David Scripka,
sous licence Apache 2.0. Voir `backend/orbis/models/wake/NOTICE`.

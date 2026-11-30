#!/usr/bin/env python3
"""Genere le corpus local d'entrainement du mot d'eveil Orbis.

Tout est synthetise sur la machine avec Piper et la synthese vocale macOS.
Aucun service reseau n'est utilise. Les positifs couvrent plusieurs voix,
debits et ponctuations de la phrase cible. Les negatifs couvrent la vie
quotidienne, les confusions phonetiques proches et du babillage.

Sortie:
  data/positives/*.wav
  data/negatives/*.wav
  data/manifest.json
"""

from __future__ import annotations

import json
import os
import subprocess
from pathlib import Path

import numpy as np
import soundfile as sf
import soxr

ROOT = Path(os.environ.get("ORBIS_KWS_DIR", Path(__file__).resolve().parent))
DATA = ROOT / "data"
POS = DATA / "positives"
NEG = DATA / "negatives"
SR = 16000
PIPER_DIR = Path(
    os.environ.get(
        "ORBIS_PIPER_DIR",
        Path(__file__).resolve().parents[2] / "data" / "voices" / "piper",
    )
)

POSITIVE_PHRASES = [
    "Orbis, réveille-toi.",
    "Orbis réveille-toi.",
    "Orbis, réveille toi.",
    "Orbis ! Réveille-toi.",
    "Orbis... réveille-toi.",
    "Orbis, réveille-toi !",
    "Euh, Orbis, réveille-toi.",
    "Bon, Orbis, réveille-toi.",
    "Alors, Orbis, réveille-toi.",
    "Hé, Orbis, réveille-toi.",
    "Orbis, réveille-toi maintenant.",
    "Orbis, réveille-toi s'il te plaît.",
    "Orbis, réveille-toi, quelle heure est-il ?",
    "Orbis, réveille-toi, mets de la musique.",
    "Orbis, réveille-toi, tu m'entends ?",
    "Orbis, réveille-toi, j'ai une question.",
    "Orbis, réveille-toi, allume la lumière.",
    "Orbis, réveille-toi, raconte-moi une histoire.",
    "Orbis, réveille-toi, donne-moi la météo.",
    "Orbis, réveille-toi, tu es là ?",
    "Orbis, réveille-toi quelle heure est-il ?",
    "Orbis réveille-toi, mets de la musique.",
]

NEGATIVE_SENTENCES = [
    "Il fait beau aujourd'hui.",
    "Quelle heure est-il à Tokyo ?",
    "J'ai besoin de faire les courses.",
    "Le train part dans dix minutes.",
    "Rappelle-moi d'acheter du pain.",
    "La réunion est reportée à demain matin.",
    "Ce film était vraiment passionnant.",
    "Attention, la route est glissante.",
    "Je vais sortir le chien avant de partir.",
    "Peux-tu baisser le volume de la télévision ?",
    "Les enfants jouent dans le jardin.",
    "Le facteur est passé ce matin.",
    "Il faut arroser les plantes ce week-end.",
    "J'ai oublié mes clés sur la table.",
    "Le dîner sera prêt vers vingt heures.",
    "Pense à fermer les volets le soir.",
    "La météo annonce de la pluie demain.",
    "Ce restaurant a d'excellents avis.",
    "Mon ordinateur portable est en charge.",
    "Le colis arrive en fin de journée.",
    "On pourrait partir en balade dimanche.",
    "La machine à laver a terminé son cycle.",
    "N'oublie pas de sortir la poubelle.",
    "Le match commence dans une heure.",
    "Cette recette demande trois œufs.",
    "Le bus est en retard ce soir.",
    "Je lis un roman passionnant en ce moment.",
    "Les vacances approchent à grands pas.",
    "Il faudra réparer la porte du garage.",
    "Le chauffage semble ne plus fonctionner.",
    "Allume la télévision s'il te plaît.",
    "Éteins la lumière du couloir.",
    "Monte le son un petit peu.",
    "Rappelle-moi demain à midi.",
    "Mets de la musique douce.",
    "Ferme les rideaux du salon.",
    "Ouvre la fenêtre de la cuisine.",
    "Donne-moi la météo de ce week-end.",
    "Lance une minuterie de dix minutes.",
    "Régale-toi avec ce gâteau.",
    "Passe-moi le sel s'il te plaît.",
    "Je voudrais un café serré.",
    "Le chat dort sur le canapé.",
    "Ton téléphone sonne depuis tout à l'heure.",
    "Il y a du courrier pour toi.",
    "On se retrouve vers quinze heures ?",
    "Ce dossier est vraiment urgent.",
    "Arrête de faire du bruit.",
    "Baisse un peu le chauffage.",
    "Où ai-je mis mes lunettes ?",
]

# Negatifs difficiles: mots proches, phrases partielles, ordre inverse.
HARD_NEGATIVES = [
    "Orbis",
    "Orbite",
    "L'orbite",
    "Orbite basse",
    "Orbite de la Terre",
    "En orbite",
    "Orbital",
    "Orbitaire",
    "Orbis, bonjour",
    "Bonjour Orbis",
    "Salut Orbis",
    "Merci Orbis",
    "Orbis, écoute",
    "Orbis, lève-toi",
    "Orbis, réveille-la",
    "Orbis, réveille-le",
    "Orbis, réveille-nous",
    "Orbis, réveille-moi",
    "Réveille-toi",
    "Réveille toi",
    "Réveille",
    "Le réveil",
    "Mon réveil",
    "Réveille-matin",
    "Or bis",
    "Hors bis",
    "Or, bis",
    "Corbs",
    "Horbis",
    "Orbi",
    "Orbiss",
    "Tada",
    "Tata",
    "Hey",
    "Hé",
    "Écoute",
    "Écoute-moi",
    "Ordinateur",
    "Assistant",
    "Bonjour",
    "Bonne nuit",
    "À demain",
    "Au revoir",
    "Qu'est-ce que tu dis ?",
    "Tu peux répéter ?",
    "Je ne t'entends pas.",
    "Passe en mode veille.",
    "Désactive le micro.",
    "L'orbite de la Terre est elliptique.",
    "Le satellite est en orbite basse.",
    "Il travaille sur une orbite polaire.",
    "Or, bis repetita.",
    "On se retrouve au bistrot.",
    "Réveille-toi, il est tard.",
    "Réveille-toi demain matin.",
    "Je vais me réveiller tôt.",
    "Tais-toi un instant.",
    "Toi et moi, on y va.",
    "Orbis, c'est moi.",
    "Orbis est un projet.",
    "Hey, tu m'écoutes ?",
    "Tata, viens ici.",
    "Quelle heure est-il ?",
    "Le trésor est caché sous le lit.",
    "La température est descendue cette nuit.",
    "Ce tissu est vraiment doux.",
    "Or, je pensais que tu viendrais.",
    "Un taxi nous attend devant la gare.",
    "Le bistro du coin est fermé.",
    "Les habitants ont été évacués.",
    "Tu bois trop de café.",
    "Elle a repris le travail hier.",
    "Il faut choisir le bon moment.",
    "Nous avons parlé de toi.",
    "Je pense souvent à toi.",
    "Assieds-toi près de la fenêtre.",
    "Lève-toi doucement.",
    "Le réveil a sonné trop tôt.",
]

BABBLE_SYLLABLES = [
    "bla", "na", "la", "ta", "pa", "ka", "tra", "fou", "gni", "pou",
    "mi", "zo", "ra", "chou", "gri", "da", "sa", "ba", "or", "bis",
    "rbi", "veille", "toi", "ré",
]

SAY_VOICES = [
    "Thomas",
    "Amélie",
    "Jacques",
    "Flo",
    "Eddy",
    "Sandy",
    "Shelley",
    "Grandma",
    "Grandpa",
    "Rocko",
]

PIPER_PROSODY = [
    (0.88, 0.55, 0.70),
    (0.95, 0.70, 0.85),
    (1.05, 0.60, 0.75),
    (1.12, 0.80, 0.90),
]


def trim_silence(audio: np.ndarray, threshold: float = 0.008, pad_ms: int = 100) -> np.ndarray:
    if audio.size == 0:
        return audio
    window = max(1, int(SR * 0.02))
    energy = np.convolve(np.abs(audio), np.ones(window) / window, mode="same")
    indexes = np.flatnonzero(energy > threshold)
    if indexes.size == 0:
        return audio[: SR // 4]
    pad = int(SR * pad_ms / 1000)
    start = max(0, int(indexes[0]) - pad)
    end = min(len(audio), int(indexes[-1]) + pad)
    return audio[start:end]


def normalize(audio: np.ndarray) -> np.ndarray:
    peak = float(np.max(np.abs(audio))) if audio.size else 0.0
    if peak > 0:
        audio = audio / peak * 0.9
    return audio.astype(np.float32)


def resample(audio: np.ndarray, source_rate: int) -> np.ndarray:
    if source_rate == SR:
        return audio.astype(np.float32)
    return soxr.resample(audio.astype(np.float32), source_rate, SR).astype(np.float32)


def write_wav(path: Path, audio: np.ndarray) -> None:
    audio = trim_silence(resample(audio, SR) if audio.dtype == np.float64 else audio)
    sf.write(path, normalize(audio), SR, subtype="PCM_16")


class Piper:
    def __init__(self) -> None:
        from piper import PiperVoice
        self.voices = {}
        for name in ("fr_FR-tom-medium", "fr_FR-siwis-medium"):
            model = PIPER_DIR / f"{name}.onnx"
            if model.exists():
                self.voices[name] = PiperVoice.load(str(model))

    def synthesize(self, text: str, voice: str, length_scale: float, noise_scale: float, noise_w: float) -> np.ndarray:
        from piper import SynthesisConfig
        handle = self.voices[voice]
        config = SynthesisConfig(
            length_scale=length_scale,
            noise_scale=noise_scale,
            noise_w_scale=noise_w,
        )
        chunks = list(handle.synthesize(text, syn_config=config))
        pcm = b"".join(chunk.audio_int16_bytes for chunk in chunks)
        audio = np.frombuffer(pcm, dtype=np.int16).astype(np.float32) / 32768.0
        return resample(audio, int(chunks[0].sample_rate))


def say(text: str, voice: str, rate: int, out: Path) -> np.ndarray | None:
    result = subprocess.run(
        ["say", "-v", voice, "-r", str(rate), "-o", str(out), "--data-format=LEI16@16000", text],
        capture_output=True,
        text=True,
    )
    if result.returncode != 0:
        return None
    audio, _ = sf.read(out, dtype="float32")
    out.unlink(missing_ok=True)
    return audio


def babble(count: int, seed: int = 7) -> list[str]:
    rng = np.random.default_rng(seed)
    out = set()
    while len(out) < count:
        length = int(rng.integers(3, 7))
        out.add("".join(str(rng.choice(BABBLE_SYLLABLES)) for _ in range(length)))
    return sorted(out)


def main() -> None:
    POS.mkdir(parents=True, exist_ok=True)
    NEG.mkdir(parents=True, exist_ok=True)
    piper = Piper()
    manifest = {"positive": [], "negative": []}
    total = 0

    for phrase_index, phrase in enumerate(POSITIVE_PHRASES):
        for voice in piper.voices:
            for scale_index, (length_scale, noise_scale, noise_w) in enumerate(PIPER_PROSODY):
                path = POS / f"pos_piper_{voice}_{phrase_index:02d}_{scale_index}.wav"
                if not path.exists():
                    audio = piper.synthesize(phrase, voice, length_scale, noise_scale, noise_w)
                    sf.write(path, normalize(trim_silence(audio)), SR, subtype="PCM_16")
                    total += 1
                manifest["positive"].append({"path": str(path), "text": phrase, "voice": voice})
        for voice in SAY_VOICES:
            for rate in (160, 185, 215):
                path = POS / f"pos_say_{voice}_{phrase_index:02d}_{rate}.wav"
                if not path.exists():
                    audio = say(phrase, voice, rate, POS / "tmp.wav")
                    if audio is None:
                        continue
                    sf.write(path, normalize(trim_silence(audio)), SR, subtype="PCM_16")
                    total += 1
                manifest["positive"].append({"path": str(path), "text": phrase, "voice": voice})
        print("positifs:", len(manifest["positive"]), "generes:", total, flush=True)

    negative_texts = NEGATIVE_SENTENCES + HARD_NEGATIVES + babble(120)
    hard_end = len(NEGATIVE_SENTENCES) + len(HARD_NEGATIVES)
    for index, text in enumerate(negative_texts):
        if len(NEGATIVE_SENTENCES) <= index < hard_end:
            voices = list(piper.voices) + SAY_VOICES
        elif index % 3 == 0:
            voices = list(piper.voices) + SAY_VOICES[:4]
        else:
            voices = ["Thomas", "Amélie", "Jacques"]
        for voice in voices:
            if voice in piper.voices:
                path = NEG / f"neg_piper_{index:03d}_{voice}.wav"
                if not path.exists():
                    audio = piper.synthesize(text, voice, 1.0, 0.667, 0.8)
                    sf.write(path, normalize(trim_silence(audio)), SR, subtype="PCM_16")
                    total += 1
            else:
                path = NEG / f"neg_say_{index:03d}_{voice}.wav"
                if not path.exists():
                    audio = say(text, voice, 185, NEG / "tmp.wav")
                    if audio is None:
                        continue
                    sf.write(path, normalize(trim_silence(audio)), SR, subtype="PCM_16")
                    total += 1
            manifest["negative"].append({"path": str(path), "text": text, "voice": voice})
        if index % 20 == 0:
            print("negatifs:", len(manifest["negative"]), "generes:", total, flush=True)

    (DATA / "manifest.json").write_text(json.dumps(manifest, ensure_ascii=False, indent=2), encoding="utf-8")
    print("Termine:", len(manifest["positive"]), "positifs,", len(manifest["negative"]), "negatifs")


if __name__ == "__main__":
    main()

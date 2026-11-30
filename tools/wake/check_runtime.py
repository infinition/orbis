#!/usr/bin/env python3
"""Verifie le modele de mot d'eveil installe avec des clips locaux.

Compare quelques positifs et negatifs du corpus genere par synth_data.py en
utilisant exactement le detecteur de l'application (orbis.wake.WakeSpotter).
"""

from __future__ import annotations

import argparse
import json
import os
import sys
from pathlib import Path

import numpy as np
import soundfile as sf
import soxr

ROOT = Path(os.environ.get("ORBIS_KWS_DIR", Path(__file__).resolve().parent))
REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO / "backend"))

from orbis.wake import WakeSpotter  # noqa: E402


def load(path: str) -> np.ndarray:
    audio, rate = sf.read(path, dtype="float32", always_2d=True)
    audio = audio.mean(axis=1)
    if rate != 16000:
        audio = soxr.resample(audio, rate, 16000)
    return (np.clip(audio, -1, 1) * 32767).astype(np.int16)


def detect(spotter: WakeSpotter, pcm: np.ndarray, lead_in: float = 1.0) -> bool:
    spotter.reset()
    pcm = np.concatenate(
        [
            np.zeros(int(16000 * lead_in), dtype=np.int16),
            pcm,
            np.zeros(32000, dtype=np.int16),
        ]
    )
    for start in range(0, len(pcm) - 320 + 1, 320):
        if spotter.process(pcm[start : start + 320].tobytes()):
            return True
    return False


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--positives", type=int, default=40)
    parser.add_argument("--negatives", type=int, default=40)
    args = parser.parse_args()

    manifest_path = ROOT / "data" / "manifest.json"
    if not manifest_path.exists():
        print(f"manifest introuvable: {manifest_path}", file=sys.stderr)
        return 2
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    spotter = WakeSpotter()

    positives = manifest["positive"][: args.positives]
    negatives = manifest["negative"][: args.negatives]
    hits = sum(detect(spotter, load(item["path"])) for item in positives)
    false = sum(detect(spotter, load(item["path"])) for item in negatives)
    print(
        "positifs %d/%d, faux positifs %d/%d"
        % (hits, len(positives), false, len(negatives))
    )
    print("seuil", spotter.threshold, "patience", spotter.patience)
    return 0 if hits > len(positives) // 2 and false == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())

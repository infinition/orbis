#!/usr/bin/env python3
"""Telecharge les features openWakeWord publiques pour l'entrainement KWS.

Deux fichiers sont recuperes depuis le dataset Hugging Face
davidscripka/openwakeword_features :

- acav100m_200k.npy : 200 000 fenetres (16, 96) float16, environ 71 h
  d'audio reel multilingue, utilisees comme negatifs generiques ;
- validation_set_features.npy : flux plat (N, 96) d'environ 11 h, utilise
  pour mesurer les faux positifs par heure.

Le fichier ACAV complet pese 17 Go. Seule sa tete est telechargee par une
requete HTTP Range, puis un en-tete .npy valide est reecrit.
"""

from __future__ import annotations

import argparse
import os
import struct
import urllib.request
from pathlib import Path

DATASET = "https://huggingface.co/datasets/davidscripka/openwakeword_features/resolve/main"
URL_ACAV = DATASET + "/openwakeword_features_ACAV100M_2000_hrs_16bit.npy"
URL_VALIDATION = DATASET + "/validation_set_features.npy"
ROOT = Path(__file__).resolve().parent
FRAMES = 16
EMBED_DIM = 96
ITEM_SIZE = 2
BLOCK = 1024 * 1024


def npy_header_offset(url: str) -> int:
    request = urllib.request.Request(url, headers={"Range": "bytes=0-255"})
    with urllib.request.urlopen(request, timeout=60) as response:
        head = response.read(256)
    if head[:6] != b"\x93NUMPY":
        raise RuntimeError("reponse inattendue: ce n'est pas un fichier npy")
    major, minor = head[6], head[7]
    if (major, minor) == (1, 0):
        header_len = struct.unpack("<H", head[8:10])[0]
        return 10 + header_len
    header_len = struct.unpack("<I", head[8:12])[0]
    return 12 + header_len


def download(url: str, path: Path, headers: dict[str, str] | None = None, label: str = "") -> int:
    request = urllib.request.Request(url, headers=headers or {})
    with urllib.request.urlopen(request, timeout=300) as response, path.open("wb") as out:
        if headers and "Range" in headers and getattr(response, "status", 206) == 200:
            path.unlink(missing_ok=True)
            raise RuntimeError("le serveur a ignore la requete Range")
        total = int(response.headers.get("Content-Length") or 0)
        done = 0
        while True:
            block = response.read(BLOCK)
            if not block:
                break
            out.write(block)
            done += len(block)
            if total:
                print(
                    "\r  %-12s %6.1f%%  (%6.0f / %6.0f Mo)"
                    % (label, 100.0 * done / total, done / 1e6, total / 1e6),
                    end="",
                    flush=True,
                )
    print()
    return done


def download_acav(dest: Path, rows: int) -> Path:
    import numpy as np

    path = dest / "acav100m_200k.npy"
    if path.exists():
        print("ACAV100M deja present:", path)
        return path
    offset = npy_header_offset(URL_ACAV)
    size = offset + rows * FRAMES * EMBED_DIM * ITEM_SIZE
    print("ACAV100M: %d fenetres (~%.0f h), ~%.0f Mo" % (rows, rows * FRAMES / 12.5 / 3600.0, size / 1e6))
    tmp = path.with_suffix(".part")
    download(URL_ACAV, tmp, {"Range": "bytes=0-%d" % (size - 1)}, "ACAV100M")
    with tmp.open("rb") as handle:
        handle.seek(offset)
        payload = handle.read(rows * FRAMES * EMBED_DIM * ITEM_SIZE)
    expected = rows * FRAMES * EMBED_DIM * ITEM_SIZE
    if len(payload) != expected:
        tmp.unlink(missing_ok=True)
        raise RuntimeError("telechargement incomplet: %d / %d octets" % (len(payload), expected))
    array = np.frombuffer(payload, dtype="<f2").reshape(rows, FRAMES, EMBED_DIM)
    with path.open("wb") as handle:
        np.lib.format.write_array(handle, array, allow_pickle=False)
    tmp.unlink(missing_ok=True)
    print("Ecrit", path, array.shape, array.dtype)
    return path


def download_validation(dest: Path) -> Path:
    path = dest / "validation_set_features.npy"
    if path.exists():
        print("Validation deja presente:", path)
        return path
    print("Validation des faux positifs (~11 h), ~185 Mo")
    download(URL_VALIDATION, path, None, "validation")
    return path


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--dest", default=str(ROOT / "features"))
    parser.add_argument("--rows", type=int, default=200000)
    parser.add_argument("--val-only", action="store_true")
    args = parser.parse_args()
    dest = Path(args.dest)
    dest.mkdir(parents=True, exist_ok=True)
    if not args.val_only:
        download_acav(dest, args.rows)
    download_validation(dest)
    print("Termine")


if __name__ == "__main__":
    main()

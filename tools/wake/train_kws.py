#!/usr/bin/env python3
"""Entraine le classifieur de mot d'eveil Orbis sur les embeddings openWakeWord.

Architecture identique aux modeles openWakeWord: l'entree est une fenetre
(16, 96) produite par le melspectrogramme et le modele d'embedding publics.
Le classifieur est un petit reseau 1536 -> 64 -> 64 -> 1.

Les positifs et negatifs locaux viennent de synthèse vocale Piper et macOS.
Les negatifs generiques viennent des features ACAV100M publiques. Le jeu de
validation openWakeWord sert a estimer les faux positifs par heure.
"""

from __future__ import annotations

import argparse
import json
import os
import random
import re
from pathlib import Path

import numpy as np
import soundfile as sf
import torch
from torch import nn

SR = 16000
WINDOW_SAMPLES = 20480
N_FRAMES = 16
EMBED_DIM = 96
WARMUP_FRAMES = 9
ROOT = Path(os.environ.get("ORBIS_KWS_DIR", Path(__file__).resolve().parent))
DATA = ROOT / "data"
FEATURES = ROOT / "features"
OUT = ROOT / "out"
MODEL_DIR = Path(
    os.environ.get(
        "ORBIS_WAKE_MODEL_DIR",
        Path(__file__).resolve().parents[2] / "backend" / "orbis" / "models" / "wake",
    )
)


def load_wav(path: Path) -> np.ndarray:
    audio, rate = sf.read(path, dtype="float32", always_2d=True)
    audio = audio.mean(axis=1)
    if rate != SR:
        import soxr
        audio = soxr.resample(audio, rate, SR)
    return audio.astype(np.float32)


def normalize_audio(audio: np.ndarray) -> np.ndarray:
    peak = float(np.max(np.abs(audio))) if audio.size else 0.0
    if peak > 0:
        audio = audio / peak * 0.85
    return np.clip(audio, -1.0, 1.0).astype(np.float32)


class Featurizer:
    def __init__(self) -> None:
        from openwakeword.utils import AudioFeatures

        melspec = MODEL_DIR / "melspectrogram.onnx"
        embedding = MODEL_DIR / "embedding_model.onnx"
        if not melspec.exists() or not embedding.exists():
            raise FileNotFoundError(
                f"modeles de traits introuvables dans {MODEL_DIR}"
            )
        self.features = AudioFeatures(
            melspec_model_path=str(melspec),
            embedding_model_path=str(embedding),
        )

    def embed(self, clips: list[np.ndarray]) -> list[np.ndarray]:
        lengths = [len(clip) for clip in clips]
        padded = np.zeros((len(clips), max(lengths)), dtype=np.int16)
        for index, clip in enumerate(clips):
            pcm = (np.clip(clip, -1.0, 1.0) * 32767).astype(np.int16)
            padded[index, : len(pcm)] = pcm
        pad = 320 - (padded.shape[1] % 320)
        if pad != 320:
            padded = np.concatenate([padded, np.zeros((len(clips), pad), dtype=np.int16)], axis=1)
        embeddings = self.features.embed_clips(padded)
        return [embeddings[index] for index in range(len(clips))]


def augmenter():
    from audiomentations import (
        AddBackgroundNoise,
        AddGaussianNoise,
        ClippingDistortion,
        Compose,
        Gain,
        LowPassFilter,
        PitchShift,
        TimeStretch,
    )
    noise_dir = ROOT / "noise"
    return Compose(
        [
            Gain(min_gain_db=-8, max_gain_db=6, p=0.8),
            AddGaussianNoise(min_amplitude=0.0005, max_amplitude=0.012, p=0.5),
            AddBackgroundNoise(str(noise_dir), min_snr_db=8, max_snr_db=28, p=0.7),
            PitchShift(min_semitones=-3, max_semitones=3, p=0.45),
            TimeStretch(min_rate=0.88, max_rate=1.12, p=0.35),
            LowPassFilter(min_cutoff_freq=3000, max_cutoff_freq=7600, p=0.3),
            ClippingDistortion(min_percentile_threshold=0, max_percentile_threshold=8, p=0.15),
        ],
        p=1.0,
    )


def make_noise() -> None:
    noise_dir = ROOT / "noise"
    noise_dir.mkdir(parents=True, exist_ok=True)
    rng = np.random.default_rng(11)
    seconds = 8
    count = SR * seconds
    t = np.arange(count) / SR
    signals = {
        "white": 0.04 * rng.standard_normal(count),
        "pink": np.cumsum(rng.standard_normal(count)).astype(np.float64),
        "brown": np.cumsum(np.cumsum(rng.standard_normal(count))).astype(np.float64),
        "hum": 0.05 * np.sin(2 * np.pi * 50 * t) + 0.02 * np.sin(2 * np.pi * 150 * t),
        "fan": 0.03 * rng.standard_normal(count) + 0.01 * np.sin(2 * np.pi * 120 * t),
    }
    for name, signal in signals.items():
        signal = signal - signal.mean()
        peak = float(np.max(np.abs(signal))) or 1.0
        sf.write(noise_dir / f"{name}.wav", (signal / peak * 0.05).astype(np.float32), SR)


def ambient(seconds: float, rng: np.random.Generator) -> np.ndarray:
    noise_dir = ROOT / "noise"
    files = sorted(noise_dir.glob("*.wav"))
    if not files:
        return np.zeros(int(SR * seconds), dtype=np.float32)
    path = files[int(rng.integers(0, len(files)))]
    audio = load_wav(path)
    if len(audio) < int(SR * seconds):
        audio = np.tile(audio, int(np.ceil(seconds * SR / len(audio))))
    start = int(rng.integers(0, len(audio) - int(SR * seconds) + 1))
    return audio[start:start + int(SR * seconds)]


# Chaque ligne d'embedding couvre 760 ms de mel, avancee de 80 ms.
ROW_SECONDS = 0.08
ROW_FIELD_SECONDS = 0.775


WAKE_VARIANTS = (
    "orbis",
    "orbiss",
    "orbice",
    "orbisse",
    "orbisses",
    "orbys",
    "orby",
    "orbi",
    "horbis",
    "horsbis",
    "aubis",
)


def wake_fraction(text: str) -> float:
    """Part approximative de l'audio occupee par le mot d'eveil."""
    low = re.sub(r"[^\w\s'-]", " ", text.lower())
    flat = re.sub(r"[^\w]+", "", low)
    found = [
        (flat.find(variant), -len(variant), variant)
        for variant in WAKE_VARIANTS
        if flat.find(variant) >= 0
    ]
    if not found:
        return 1.0
    start, negative_length, _ = min(found)
    end = start - negative_length
    tail = flat[end:]
    if not tail:
        return 1.0
    return end / max(1, len(flat))


def windows_for_positive(
    embedding: np.ndarray, phrase_end: float, spread: float = 0.8
) -> list[np.ndarray]:
    """Fenetres 16 x 96 dont la derniere ligne couvre la fin de la phrase."""
    frames = len(embedding)
    if frames < N_FRAMES + WARMUP_FRAMES:
        return []

    def row_for(seconds: float) -> int:
        return int(round((seconds - ROW_FIELD_SECONDS) / ROW_SECONDS))

    first = max(WARMUP_FRAMES, row_for(phrase_end - 0.1) - N_FRAMES + 1)
    last = min(frames - N_FRAMES, row_for(phrase_end + spread) - N_FRAMES + 1)
    out = []
    for start in range(first, last + 1):
        out.append(embedding[start:start + N_FRAMES])
    return out


def windows_for_negative(embedding: np.ndarray, stride: int = 2) -> list[np.ndarray]:
    out = []
    for start in range(WARMUP_FRAMES, len(embedding) - N_FRAMES + 1, stride):
        out.append(embedding[start:start + N_FRAMES])
    return out


def build_local(manifest: dict, featurizer: Featurizer, seed: int = 0) -> tuple[np.ndarray, np.ndarray, np.ndarray]:
    rng = np.random.default_rng(seed)
    aug = augmenter()
    X: list[np.ndarray] = []
    y: list[int] = []
    groups: list[int] = []
    group_id = 0

    positives = manifest["positive"]
    for item in positives:
        audio = normalize_audio(load_wav(Path(item["path"])))
        for _ in range(3):
            context = ambient(1.5, rng)
            clip = np.concatenate([context, audio, ambient(2.0, rng)])
            if len(clip) < SR * 2.6:
                pad = int(SR * 2.6) - len(clip)
                clip = np.concatenate([clip, np.zeros(pad, dtype=np.float32)])
            phrase_end = 1.5 + (len(audio) / SR) * wake_fraction(str(item.get("text", "")))
            clip = aug(samples=clip, sample_rate=SR)
            embedding = featurizer.embed([clip])[0]
            for window in windows_for_positive(embedding, phrase_end):
                X.append(window)
                y.append(1)
                groups.append(group_id)
        group_id += 1

    for item in manifest["negative"]:
        audio = normalize_audio(load_wav(Path(item["path"])))
        pattern = np.concatenate([ambient(1.0, rng), audio, ambient(1.0, rng)])
        target = SR * 6
        if len(pattern) < target:
            pattern = np.tile(pattern, int(np.ceil(target / len(pattern))))
        clip = aug(samples=pattern, sample_rate=SR)
        embedding = featurizer.embed([clip])[0]
        for window in windows_for_negative(embedding):
            X.append(window)
            y.append(0)
            groups.append(group_id)
        group_id += 1

    return np.stack(X).astype(np.float32), np.asarray(y, dtype=np.int32), np.asarray(groups, dtype=np.int32)


def silence_windows(featurizer: Featurizer, count: int, seed: int = 0) -> np.ndarray:
    rng = np.random.default_rng(seed)
    clips = []
    for _ in range(count):
        duration = float(rng.uniform(1.8, 3.5))
        kind = int(rng.integers(0, 4))
        if kind == 0:
            clip = np.zeros(int(SR * duration), dtype=np.float32)
        elif kind == 1:
            clip = 0.003 * rng.standard_normal(int(SR * duration)).astype(np.float32)
        elif kind == 2:
            clip = 0.02 * np.sin(2 * np.pi * float(rng.uniform(40, 120)) * np.arange(int(SR * duration)) / SR)
            clip = clip.astype(np.float32)
        else:
            clip = ambient(duration, rng)
        clips.append(clip)
    out = []
    for embedding in featurizer.embed(clips):
        out.extend(windows_for_negative(embedding, stride=3))
    return np.stack(out).astype(np.float32)


class WakeNet(nn.Module):
    def __init__(self) -> None:
        super().__init__()
        self.net = nn.Sequential(
            nn.Flatten(),
            nn.Linear(N_FRAMES * EMBED_DIM, 64),
            nn.LayerNorm(64),
            nn.ReLU(),
            nn.Linear(64, 64),
            nn.LayerNorm(64),
            nn.ReLU(),
            nn.Linear(64, 1),
        )

    def forward(self, x: torch.Tensor) -> torch.Tensor:
        return self.net(x)


def score_batches(model: nn.Module, arrays: list[np.ndarray], batch: int = 512) -> np.ndarray:
    model.eval()
    scores = []
    with torch.no_grad():
        for array in arrays:
            for start in range(0, len(array), batch):
                chunk = torch.from_numpy(array[start:start + batch])
                logits = model(chunk)
                scores.append(torch.sigmoid(logits).numpy().ravel())
    return np.concatenate(scores)


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--epochs", type=int, default=40)
    parser.add_argument("--batch", type=int, default=256)
    parser.add_argument("--negatives", type=int, default=8000)
    parser.add_argument("--acav", type=int, default=120000)
    parser.add_argument("--mine", type=int, default=20000)
    parser.add_argument("--refresh", action="store_true")
    args = parser.parse_args()
    random.seed(0)
    np.random.seed(0)
    torch.manual_seed(0)

    make_noise()
    manifest = json.loads((DATA / "manifest.json").read_text(encoding="utf-8"))
    print("corpus:", len(manifest["positive"]), "positifs,", len(manifest["negative"]), "negatifs")
    featurizer = Featurizer()
    cache = OUT / "local_features.npz"
    if cache.exists() and not args.refresh:
        cached = np.load(cache)
        X, y, groups = cached["X"], cached["y"], cached["groups"]
    else:
        X, y, groups = build_local(manifest, featurizer)
        OUT.mkdir(parents=True, exist_ok=True)
        np.savez(cache, X=X, y=y, groups=groups)
    print("fenetres locales:", X.shape, "positives:", int(y.sum()), "negatives:", int((y == 0).sum()))

    silence = silence_windows(featurizer, 80)
    X = np.concatenate([X, silence], axis=0)
    y = np.concatenate([y, np.zeros(len(silence), dtype=np.int32)])
    groups = np.concatenate([groups, np.arange(len(silence)) + groups.max() + 1])

    unique_groups = np.unique(groups)
    rng = np.random.default_rng(42)
    val_groups = set(rng.choice(unique_groups, size=max(1, int(len(unique_groups) * 0.15)), replace=False).tolist())
    val_mask = np.array([group in val_groups for group in groups])
    train_mask = ~val_mask
    X_train, y_train = X[train_mask], y[train_mask]
    X_val, y_val = X[val_mask], y[val_mask]
    print("train:", X_train.shape, "val:", X_val.shape)

    acav_path = FEATURES / "acav100m_200k.npy"
    acav = np.load(acav_path, mmap_mode="r")
    acav_count = min(args.acav, len(acav))
    acav_indices = np.random.default_rng(7).choice(len(acav), size=acav_count, replace=False)
    acav = acav[acav_indices]
    print("negatifs ACAV:", acav.shape)

    pos_train = X_train[y_train == 1]
    neg_train = X_train[y_train == 0]
    acav_base = acav
    loss_fn = nn.BCEWithLogitsLoss(pos_weight=torch.tensor(1.5))

    def fit(model: nn.Module, epochs: int, lr: float, hard_pool: np.ndarray | None = None) -> dict:
        optimizer = torch.optim.AdamW(model.parameters(), lr=lr, weight_decay=1e-3)
        best_loss = float("inf")
        best_state = {key: value.detach().clone() for key, value in model.state_dict().items()}
        stale = 0
        for epoch in range(1, epochs + 1):
            model.train()
            pos_perm = np.random.permutation(len(pos_train))
            neg_count = args.negatives
            neg_local_count = neg_count // 2
            neg_acav_count = neg_count - neg_local_count
            local_idx = np.random.choice(
                len(neg_train), size=min(neg_local_count, len(neg_train)), replace=False
            )
            if hard_pool is not None and len(hard_pool):
                hard_count = min(len(hard_pool), neg_acav_count // 2)
                hard_idx = np.random.choice(len(hard_pool), size=hard_count, replace=False)
                rest = neg_acav_count - hard_count
                base_idx = np.random.choice(len(acav_base), size=min(rest, len(acav_base)), replace=False)
                acav_part = np.concatenate([hard_pool[hard_idx], acav_base[base_idx]], axis=0)
            else:
                base_idx = np.random.choice(
                    len(acav_base), size=min(neg_acav_count, len(acav_base)), replace=False
                )
                acav_part = acav_base[base_idx]
            batches: list[tuple[np.ndarray, float]] = []
            for start in range(0, len(pos_perm), args.batch):
                batches.append((pos_train[pos_perm[start:start + args.batch]], 1.0))
            for start in range(0, len(local_idx), args.batch):
                batches.append((neg_train[local_idx[start:start + args.batch]], 0.0))
            for start in range(0, len(acav_part), args.batch):
                batches.append(
                    (np.asarray(acav_part[start:start + args.batch], dtype=np.float32), 0.0)
                )
            random.shuffle(batches)
            total_loss = 0.0
            total_count = 0
            for batch, label in batches:
                xb = torch.from_numpy(batch)
                yb = torch.full((len(batch), 1), label, dtype=torch.float32)
                optimizer.zero_grad()
                logits = model(xb)
                loss = loss_fn(logits, yb)
                loss.backward()
                optimizer.step()
                total_loss += float(loss.item()) * len(batch)
                total_count += len(batch)
            val_scores = score_batches(model, [X_val])
            val_loss = float(
                nn.functional.binary_cross_entropy(
                    torch.from_numpy(val_scores).clamp(1e-6, 1 - 1e-6),
                    torch.from_numpy(y_val.astype(np.float32)),
                ).item()
            )
            pos_scores = val_scores[y_val == 1]
            neg_scores = val_scores[y_val == 0]
            print(
                "epoch %02d loss %.4f val %.4f pos %.3f neg %.3f"
                % (
                    epoch,
                    total_loss / max(1, total_count),
                    val_loss,
                    pos_scores.mean(),
                    neg_scores.mean(),
                ),
                flush=True,
            )
            if val_loss < best_loss - 1e-5:
                best_loss = val_loss
                best_state = {
                    key: value.detach().clone() for key, value in model.state_dict().items()
                }
                stale = 0
            else:
                stale += 1
                if stale >= 6:
                    print("arret anticipe")
                    break
        return best_state

    model = WakeNet()
    best_state = fit(model, args.epochs, 1.2e-3)
    model.load_state_dict(best_state)

    if args.mine > 0:
        print("minage des faux positifs ACAV...")
        acav_scores = score_batches(model, [np.asarray(acav_base, dtype=np.float32)])
        order = np.argsort(-acav_scores)[: args.mine]
        hard_pool = acav_base[order]
        print(
            "negatifs difficiles: %d, score max %.3f"
            % (len(hard_pool), float(acav_scores[order[0]]))
        )
        model = WakeNet()
        best_state = fit(model, args.epochs, 4e-4, hard_pool=hard_pool)
        model.load_state_dict(best_state)
    OUT.mkdir(parents=True, exist_ok=True)
    torch.save(best_state, OUT / "orbis_wake.pt")
    onnx_path = OUT / "orbis_wake.onnx"
    model.eval()
    dummy = torch.zeros(1, N_FRAMES, EMBED_DIM, dtype=torch.float32)
    torch.onnx.export(
        model,
        dummy,
        str(onnx_path),
        input_names=["input"],
        output_names=["output"],
        opset_version=18,
        dynamic_axes={"input": {0: "batch"}, "output": {0: "batch"}},
    )
    # onnxruntime refuse un modele dont les poids sont dans un fichier .data.
    import onnx

    exported = onnx.load(str(onnx_path))
    onnx.save_model(exported, str(onnx_path), save_as_external_data=False)
    onnx_path.with_name(onnx_path.name + ".data").unlink(missing_ok=True)
    print("exporte:", onnx_path)

    train_scores = score_batches(model, [X_train])
    val_scores = score_batches(model, [X_val])
    val_pos = val_scores[y_val == 1]
    val_neg = val_scores[y_val == 0]

    validation_path = FEATURES / "validation_set_features.npy"
    fp_hour = None
    fp_max = None
    stream_scores = None
    stream_hours = None
    if validation_path.exists():
        stream = np.load(validation_path, mmap_mode="r")
        n_windows = len(stream) - N_FRAMES + 1
        view = np.lib.stride_tricks.sliding_window_view(stream, N_FRAMES, axis=0)
        stream_scores = np.empty(n_windows, dtype=np.float32)
        batch = 16384
        for start in range(0, n_windows, batch):
            stop = min(start + batch, n_windows)
            block = np.ascontiguousarray(
                np.moveaxis(view[start:stop], -1, 1), dtype=np.float32
            )
            stream_scores[start:stop] = score_batches(model, [block])
        stream_hours = n_windows * ROW_SECONDS / 3600.0
        fp_max = float(np.max(stream_scores))
        print("validation publique: %.1f h, %d fenetres" % (stream_hours, n_windows))

    def false_events(threshold: float, patience: int = 2) -> int:
        if stream_scores is None:
            return 0
        above = (stream_scores >= threshold).astype(np.int8)
        edges = np.flatnonzero(np.diff(np.concatenate(([0], above, [0]))))
        runs = edges[1::2] - edges[0::2]
        return int((runs >= patience).sum())

    thresholds = np.linspace(0.05, 0.99, 95)
    if stream_scores is not None:
        feasible = []
        for threshold in thresholds:
            recall = float((val_pos >= threshold).mean())
            per_hour = false_events(float(threshold)) / max(stream_hours, 1e-9)
            if per_hour <= 0.5 and recall >= 0.95:
                feasible.append((float(threshold), recall, per_hour))
        if feasible:
            best_threshold, best_recall, chosen_fp = min(feasible, key=lambda item: item[0])
        else:
            fallback = []
            for threshold in thresholds:
                recall = float((val_pos >= threshold).mean())
                per_hour = false_events(float(threshold)) / max(stream_hours, 1e-9)
                if per_hour <= 0.5:
                    fallback.append((float(threshold), recall, per_hour))
            if fallback:
                best_threshold, best_recall, chosen_fp = min(fallback, key=lambda item: item[0])
            else:
                best_threshold = 0.9
                best_recall = float((val_pos >= best_threshold).mean())
                chosen_fp = false_events(best_threshold) / max(stream_hours, 1e-9)
        fp_hour = chosen_fp
        print(
            "seuil %.3f: rappel local %.3f, faux reveils %.2f/h"
            % (best_threshold, best_recall, fp_hour)
        )
        print("seuil  rappel  faux/h")
        for threshold in (0.7, 0.8, 0.9, 0.95, 0.97, 0.98, 0.99, 0.995):
            recall = float((val_pos >= threshold).mean())
            per_hour = false_events(float(threshold)) / max(stream_hours, 1e-9)
            print("%.3f   %.3f   %.2f" % (threshold, recall, per_hour))
    else:
        best_threshold = 0.5
        best_f1 = -1.0
        for threshold in thresholds:
            tpr = float((val_pos >= threshold).mean())
            fpr = float((val_neg >= threshold).mean())
            f1 = 2 * tpr * (1 - fpr) / max(1e-9, tpr + 1 - fpr)
            if tpr >= 0.95 and f1 > best_f1:
                best_f1 = f1
                best_threshold = float(threshold)

    meta = {
        "label": "orbis_wake",
        "phrase": "Orbis",
        "threshold": round(best_threshold, 3),
        "sample_rate": SR,
        "frame_samples": 1280,
        "patience": 2,
        "model": onnx_path.name,
        "melspec_model": "melspectrogram.onnx",
        "embedding_model": "embedding_model.onnx",
        "metrics": {
            "val_pos_mean": float(val_pos.mean()),
            "val_pos_min": float(val_pos.min()),
            "val_neg_mean": float(val_neg.mean()),
            "val_neg_max": float(val_neg.max()),
            "val_pos_recall": float((val_pos >= best_threshold).mean()),
            "val_neg_fpr": float((val_neg >= best_threshold).mean()),
            "train_pos_mean": float(train_scores[y_train == 1].mean()),
            "train_neg_mean": float(train_scores[y_train == 0].mean()),
            "oww_max": fp_max,
            "oww_false_per_hour": fp_hour,
        },
    }
    (OUT / "orbis_wake.json").write_text(json.dumps(meta, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps(meta, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()

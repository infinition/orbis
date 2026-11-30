"""Détection locale du mot d'éveil avec un classifieur openWakeWord.

Le modèle est un petit réseau entraîné pour le nom « Orbis » et ses variantes
acoustiques proches. Il consomme les embeddings du melspectrogramme et du
modèle d'embedding openWakeWord, tous deux embarqués dans le projet. Le calcul
des features est réimplémenté ici avec onnxruntime, sans dépendre du paquet
openwakeword.
Aucun appel réseau n'est effectué au démarrage ni pendant l'écoute.
"""

from __future__ import annotations

import json
import logging
from collections import deque
from pathlib import Path

import numpy as np

from .config import WAKE_MODEL_DIR, WAKE_PHRASE

logger = logging.getLogger(__name__)

FRAME_SAMPLES = 1280
WARMUP_FRAMES = 5
DEFAULT_THRESHOLD = 0.7
DEFAULT_PATIENCE = 2
COOLDOWN_SECONDS = 1.0
MEL_BINS = 32
EMBED_DIM = 96


class WakeModelError(RuntimeError):
    def __init__(self, code: str) -> None:
        super().__init__(code)
        self.code = code


def model_available() -> bool:
    return all(
        (WAKE_MODEL_DIR / name).exists()
        for name in (
            "orbis_wake.onnx",
            "orbis_wake.json",
            "melspectrogram.onnx",
            "embedding_model.onnx",
        )
    )


class WakeFeatures:
    """Melspectrogramme et embeddings openWakeWord, en flux continu."""

    def __init__(self, melspec_path: Path, embedding_path: Path) -> None:
        import onnxruntime as ort

        options = ort.SessionOptions()
        options.inter_op_num_threads = 1
        options.intra_op_num_threads = 1
        self._melspec = ort.InferenceSession(
            str(melspec_path), sess_options=options, providers=["CPUExecutionProvider"]
        )
        self._embedding = ort.InferenceSession(
            str(embedding_path), sess_options=options, providers=["CPUExecutionProvider"]
        )
        self._melspec_input = self._melspec.get_inputs()[0].name
        self._embedding_input = self._embedding.get_inputs()[0].name
        self.reset()

    def reset(self) -> None:
        self.raw_data_buffer: deque[int] = deque(maxlen=160000)
        self.melspectrogram_buffer = np.ones((76, MEL_BINS), dtype=np.float32)
        self.melspectrogram_max_len = 970
        self.accumulated_samples = 0
        self.raw_data_remainder = np.empty(0, dtype=np.int16)
        rng = np.random.default_rng(0)
        self.feature_buffer = self._get_embeddings(
            rng.integers(-1000, 1000, 16000 * 4, dtype=np.int16)
        )
        self.feature_buffer_max_len = 120

    def _melspectrogram(self, samples: np.ndarray) -> np.ndarray:
        if samples.dtype != np.int16:
            samples = samples.astype(np.int16)
        if samples.ndim == 1:
            samples = samples[None, :]
        samples = samples.astype(np.float32)
        output = self._melspec.run(None, {self._melspec_input: samples})[0]
        return np.squeeze(output) / 10.0 + 2.0

    def _embedding_predict(self, windows: np.ndarray) -> np.ndarray:
        output = self._embedding.run(None, {self._embedding_input: windows})[0]
        return np.squeeze(output)

    def _get_embeddings(self, samples: np.ndarray) -> np.ndarray:
        spec = self._melspectrogram(samples)
        windows = []
        for index in range(0, spec.shape[0], 8):
            window = spec[index:index + 76]
            if window.shape[0] == 76:
                windows.append(window)
        if not windows:
            return np.zeros((0, EMBED_DIM), dtype=np.float32)
        batch = np.expand_dims(np.asarray(windows), axis=-1).astype(np.float32)
        return self._embedding_predict(batch)

    def _buffer_raw(self, samples: np.ndarray) -> None:
        self.raw_data_buffer.extend(samples.tolist())

    def _streaming_melspectrogram(self, count: int) -> None:
        if len(self.raw_data_buffer) < 400:
            raise ValueError("pas assez d'échantillons pour le melspectrogramme")
        recent = np.asarray(list(self.raw_data_buffer)[-count - 480:], dtype=np.int16)
        self.melspectrogram_buffer = np.vstack(
            (self.melspectrogram_buffer, self._melspectrogram(recent))
        )
        if self.melspectrogram_buffer.shape[0] > self.melspectrogram_max_len:
            self.melspectrogram_buffer = self.melspectrogram_buffer[
                -self.melspectrogram_max_len:
            ]

    def __call__(self, samples: np.ndarray) -> int:
        processed = 0
        if self.raw_data_remainder.shape[0] != 0:
            samples = np.concatenate((self.raw_data_remainder, samples))
            self.raw_data_remainder = np.empty(0, dtype=np.int16)

        if self.accumulated_samples + samples.shape[0] >= FRAME_SAMPLES:
            remainder = (self.accumulated_samples + samples.shape[0]) % FRAME_SAMPLES
            if remainder:
                even = samples[:-remainder]
                self._buffer_raw(even)
                self.accumulated_samples += len(even)
                self.raw_data_remainder = samples[-remainder:]
            else:
                self._buffer_raw(samples)
                self.accumulated_samples += samples.shape[0]
                self.raw_data_remainder = np.empty(0, dtype=np.int16)
        else:
            self.accumulated_samples += samples.shape[0]
            self._buffer_raw(samples)

        if (
            self.accumulated_samples >= FRAME_SAMPLES
            and self.accumulated_samples % FRAME_SAMPLES == 0
        ):
            self._streaming_melspectrogram(self.accumulated_samples)
            for index in range(self.accumulated_samples // FRAME_SAMPLES - 1, -1, -1):
                offset = -8 * index
                if offset == 0:
                    offset = len(self.melspectrogram_buffer)
                window = self.melspectrogram_buffer[-76 + offset:offset]
                window = window.astype(np.float32)[None, :, :, None]
                if window.shape[1] == 76:
                    self.feature_buffer = np.vstack(
                        (self.feature_buffer, self._embedding_predict(window))
                    )
            processed = self.accumulated_samples
            self.accumulated_samples = 0

        if self.feature_buffer.shape[0] > self.feature_buffer_max_len:
            self.feature_buffer = self.feature_buffer[-self.feature_buffer_max_len:]
        return processed if processed else self.accumulated_samples

    def get_features(self, count: int = 16) -> np.ndarray:
        return self.feature_buffer[-count:][None,].astype(np.float32)


class WakeSpotter:
    """Détecteur à faible coût, appelé sur des trames PCM16 de 16 kHz."""

    def __init__(self, model_dir: Path | None = None, threshold: float | None = None) -> None:
        directory = Path(model_dir) if model_dir is not None else WAKE_MODEL_DIR
        metadata_path = directory / "orbis_wake.json"
        if not metadata_path.exists():
            raise WakeModelError("wake_model_missing")
        try:
            self.metadata = json.loads(metadata_path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError) as error:
            raise WakeModelError("wake_model_invalid") from error

        model_path = directory / str(self.metadata.get("model") or "orbis_wake.onnx")
        melspec_path = directory / str(
            self.metadata.get("melspec_model") or "melspectrogram.onnx"
        )
        embedding_path = directory / str(
            self.metadata.get("embedding_model") or "embedding_model.onnx"
        )
        for path in (model_path, melspec_path, embedding_path):
            if not path.exists():
                raise WakeModelError("wake_model_missing")

        try:
            import onnxruntime as ort
        except ImportError as error:
            raise WakeModelError("wake_runtime_missing") from error

        self.phrase = str(self.metadata.get("phrase") or WAKE_PHRASE)
        self.threshold = float(
            threshold if threshold is not None else self.metadata.get("threshold", DEFAULT_THRESHOLD)
        )
        self.patience = max(1, int(self.metadata.get("patience", DEFAULT_PATIENCE)))

        options = ort.SessionOptions()
        options.inter_op_num_threads = 1
        options.intra_op_num_threads = 1
        self._session = ort.InferenceSession(
            str(model_path), sess_options=options, providers=["CPUExecutionProvider"]
        )
        self._input = self._session.get_inputs()[0].name
        self._output = self._session.get_outputs()[0].name
        self._features = WakeFeatures(melspec_path, embedding_path)
        self._pending = np.empty(0, dtype=np.int16)
        self._frames = 0
        self._streak = 0
        self._last_score = 0.0
        self._cooldown_samples = 0
        self.reset()

    def reset(self) -> None:
        self._features.reset()
        self._pending = np.empty(0, dtype=np.int16)
        self._frames = 0
        self._streak = 0
        self._last_score = 0.0
        self._cooldown_samples = 0

    def process(self, pcm: bytes) -> bool:
        """Ajoute du PCM16 et renvoie True si la phrase vient d'être détectée."""
        if self._cooldown_samples > 0:
            self._cooldown_samples -= len(pcm) // 2
            return False
        if len(pcm) == 0:
            return False
        samples = np.frombuffer(pcm, dtype="<i2")
        self._pending = np.concatenate([self._pending, samples])
        detected = False
        while len(self._pending) >= FRAME_SAMPLES:
            chunk = self._pending[:FRAME_SAMPLES]
            self._pending = self._pending[FRAME_SAMPLES:]
            prepared = self._features(chunk)
            if prepared < FRAME_SAMPLES:
                continue
            features = self._features.get_features(16)
            output = self._session.run([self._output], {self._input: features})[0]
            logit = float(np.asarray(output).ravel()[0])
            score = 1.0 / (1.0 + np.exp(-logit))
            self._last_score = score
            self._frames += 1
            if self._frames <= WARMUP_FRAMES:
                self._streak = 0
                continue
            if score >= self.threshold:
                self._streak += 1
                if self._streak >= self.patience:
                    detected = True
                    self._cooldown_samples = int(COOLDOWN_SECONDS * 16000)
                    break
            else:
                self._streak = 0
        if detected:
            logger.info("Mot d'éveil détecté: %s (score %.3f)", self.phrase, self._last_score)
            self._pending = np.empty(0, dtype=np.int16)
            self._streak = 0
        return detected

    @property
    def last_score(self) -> float:
        return self._last_score

    def close(self) -> None:
        self._session = None
        self._features = None

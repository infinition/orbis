"""Traitement audio: niveaux, VAD, rééchantillonnage et WAV."""

from __future__ import annotations

import io
import math
import wave
from dataclasses import dataclass, field

import numpy as np

try:
    import soxr
except Exception:  # pragma: no cover - soxr est optionnel au démarrage
    soxr = None

SAMPLE_RATE = 16000
OUTPUT_RATE = 24000
FRAME_MS = 20
FRAME_SAMPLES = SAMPLE_RATE * FRAME_MS // 1000
FRAME_BYTES = FRAME_SAMPLES * 2


def pcm16_rms(frame: bytes) -> float:
    """Niveau RMS normalisé entre 0 et 1 pour un bloc PCM16 LE."""
    if len(frame) < 2:
        return 0.0
    samples = np.frombuffer(frame, dtype="<i2").astype(np.float32) / 32768.0
    if samples.size == 0:
        return 0.0
    return float(np.sqrt(np.mean(samples * samples)))


def pcm16_to_float(frame: bytes) -> np.ndarray:
    return np.frombuffer(frame, dtype="<i2").astype(np.float32) / 32768.0


def float_to_pcm16(samples: np.ndarray) -> bytes:
    clipped = np.clip(samples, -1.0, 1.0)
    return (clipped * 32767.0).astype("<i2").tobytes()


def resample_pcm16(pcm: bytes, source_rate: int, target_rate: int) -> bytes:
    if source_rate == target_rate or len(pcm) == 0:
        return pcm
    samples = pcm16_to_float(pcm)
    if soxr is not None:
        converted = soxr.resample(samples, source_rate, target_rate)
    else:
        duration = samples.size / source_rate
        count = max(1, int(round(duration * target_rate)))
        source_positions = np.linspace(0.0, samples.size - 1, samples.size)
        target_positions = np.linspace(0.0, samples.size - 1, count)
        converted = np.interp(target_positions, source_positions, samples)
    return float_to_pcm16(converted)


def wav_bytes(samples: np.ndarray, sample_rate: int) -> bytes:
    """Construit un WAV PCM16 mono en mémoire."""
    pcm = float_to_pcm16(samples) if samples.dtype != np.int16 else samples.tobytes()
    buffer = io.BytesIO()
    with wave.open(buffer, "wb") as handle:
        handle.setnchannels(1)
        handle.setsampwidth(2)
        handle.setframerate(sample_rate)
        handle.writeframes(pcm)
    return buffer.getvalue()


def pcm16_wav_bytes(pcm: bytes, sample_rate: int) -> bytes:
    """Ajoute un en-tête WAV à du PCM16 LE mono."""
    return wav_bytes(np.frombuffer(pcm, dtype="<i2"), sample_rate)


def read_wav(data: bytes) -> tuple[np.ndarray, int]:
    """Lit un WAV PCM et renvoie des échantillons flottants mono."""
    with wave.open(io.BytesIO(data), "rb") as handle:
        channels = handle.getnchannels()
        width = handle.getsampwidth()
        rate = handle.getframerate()
        frames = handle.readframes(handle.getnframes())
    if width != 2:
        raise ValueError("WAV non PCM16")
    samples = np.frombuffer(frames, dtype="<i2").astype(np.float32) / 32768.0
    if channels > 1:
        samples = samples.reshape(-1, channels).mean(axis=1)
    return samples, rate


@dataclass
class EndpointEvent:
    kind: str
    level: float = 0.0


@dataclass
class Endpointer:
    """VAD à seuil adaptatif avec hystérésis et durée minimale."""

    sensitivity: float = 0.5
    silence_ms: int = 700
    min_speech_ms: int = 250
    noise_floor: float = 0.004
    speaking: bool = False
    voiced_ms: float = 0.0
    silent_ms: float = 0.0
    _hot_frames: int = 0
    _hot_ms: float = 0.0
    _cold_frames: int = 0
    _events: list[EndpointEvent] = field(default_factory=list)

    def __post_init__(self) -> None:
        self.sensitivity = min(1.0, max(0.0, float(self.sensitivity)))

    def threshold(self) -> float:
        multiplier = 4.0 - self.sensitivity * 2.5
        return max(0.005, self.noise_floor * multiplier)

    def process(self, frame: bytes) -> list[EndpointEvent]:
        level = pcm16_rms(frame)
        frame_ms = len(frame) / (SAMPLE_RATE * 2) * 1000.0
        events: list[EndpointEvent] = []
        threshold = self.threshold()

        if self.speaking:
            if level < threshold * 0.65:
                self.silent_ms += frame_ms
                self._cold_frames += 1
            else:
                self.silent_ms = 0.0
                self._cold_frames = 0
                self.voiced_ms += frame_ms
            if self.silent_ms >= self.silence_ms and self.voiced_ms >= self.min_speech_ms:
                self.speaking = False
                self.silent_ms = 0.0
                self.voiced_ms = 0.0
                events.append(EndpointEvent("speech_end", level))
        else:
            if level >= threshold:
                self._hot_frames += 1
                self._hot_ms += frame_ms
                required = max(self.min_speech_ms, frame_ms * 3)
                if self._hot_ms >= required:
                    self.speaking = True
                    self.voiced_ms = self._hot_ms
                    self.silent_ms = 0.0
                    self._hot_ms = 0.0
                    self._cold_frames = 0
                    events.append(EndpointEvent("speech_start", level))
            else:
                self._hot_frames = 0
                self._hot_ms = 0.0
                # Le bruit de fond ne doit pas être contaminé par la voix.
                self.noise_floor = 0.98 * self.noise_floor + 0.02 * level

        return events

    def reset(self) -> None:
        self.speaking = False
        self.voiced_ms = 0.0
        self.silent_ms = 0.0
        self._hot_frames = 0
        self._hot_ms = 0.0
        self._cold_frames = 0

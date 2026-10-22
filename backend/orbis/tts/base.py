"""Types communs aux moteurs de synthèse vocale."""

from __future__ import annotations

import asyncio
from abc import ABC, abstractmethod
from dataclasses import dataclass, field

import numpy as np


@dataclass(frozen=True)
class TTSVoice:
    id: str
    name: str
    locale: str
    engine: str
    gender: str | None = None
    quality: str | None = None
    sample_rate: int | None = None

    def as_dict(self) -> dict:
        return {
            "id": self.id,
            "name": self.name,
            "locale": self.locale,
            "engine": self.engine,
            "gender": self.gender,
            "quality": self.quality,
            "sample_rate": self.sample_rate,
        }


@dataclass
class AudioClip:
    pcm: bytes
    sample_rate: int
    latency_ms: float
    engine: str
    voice: str
    metadata: dict = field(default_factory=dict)

    @property
    def duration_ms(self) -> float:
        if not self.sample_rate:
            return 0.0
        return len(self.pcm) / 2 / self.sample_rate * 1000.0


def samples_to_pcm16(samples: np.ndarray) -> bytes:
    array = np.asarray(samples, dtype=np.float32)
    if array.ndim > 1:
        array = array.reshape(-1, array.shape[-1]).mean(axis=-1)
    return (np.clip(array, -1.0, 1.0) * 32767.0).astype("<i2").tobytes()


class TTSEngine(ABC):
    id: str = "base"
    label: str = "Base"
    reason: str | None = None
    _semaphore: asyncio.Semaphore

    def __init__(self) -> None:
        self._semaphore = asyncio.Semaphore(2)
        self.reason = None

    @property
    def available(self) -> bool:
        return self.reason is None

    @abstractmethod
    async def list_voices(self) -> list[TTSVoice]:
        raise NotImplementedError

    @abstractmethod
    async def synthesize(self, text: str, voice_id: str, speed: float = 1.0) -> AudioClip:
        raise NotImplementedError

    async def close(self) -> None:
        return None

    def status(self) -> dict:
        return {
            "id": self.id,
            "label": self.label,
            "available": self.available,
            "reason": self.reason,
        }

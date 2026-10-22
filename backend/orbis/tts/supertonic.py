"""Synthèse vocale avec Supertonic."""

from __future__ import annotations

import asyncio
import importlib.util
import time

import numpy as np

from ..config import SUPERTONIC_DIR
from .base import AudioClip, TTSEngine, TTSVoice, samples_to_pcm16

VOICES = (
    ("F1", "female"),
    ("F2", "female"),
    ("F3", "female"),
    ("F4", "female"),
    ("F5", "female"),
    ("M1", "male"),
    ("M2", "male"),
    ("M3", "male"),
    ("M4", "male"),
    ("M5", "male"),
)


class SupertonicEngine(TTSEngine):
    id = "supertonic"
    label = "Supertonic"

    def __init__(self) -> None:
        super().__init__()
        self._tts = None
        self._styles: dict[str, object] = {}
        self._lock = asyncio.Lock()
        if importlib.util.find_spec("supertonic") is None:
            self.reason = "supertonic_missing"
        elif not SUPERTONIC_DIR.exists():
            self.reason = "model_missing"

    async def list_voices(self) -> list[TTSVoice]:
        return [
            TTSVoice(
                id=identifier,
                name=identifier,
                locale="fr_FR",
                engine=self.id,
                gender=gender,
                quality="medium",
                sample_rate=44100,
            )
            for identifier, gender in VOICES
        ]

    async def default_voice_id(self) -> str | None:
        return "F1"

    def _load(self):
        from supertonic import TTS

        return TTS(model="supertonic-3", model_dir=str(SUPERTONIC_DIR), auto_download=False)

    async def _ensure_loaded(self) -> None:
        if self._tts is not None:
            return
        self._tts = await asyncio.to_thread(self._load)

    async def synthesize(self, text: str, voice_id: str, speed: float = 1.0) -> AudioClip:
        if self.reason:
            raise RuntimeError(self.reason)
        known = {identifier for identifier, _ in VOICES}
        identifier = voice_id if voice_id in known else "F1"
        started = time.perf_counter()
        async with self._semaphore, self._lock:
            await self._ensure_loaded()
            assert self._tts is not None
            style = self._styles.get(identifier)
            if style is None:
                style = await asyncio.to_thread(self._tts.get_voice_style, identifier)
                self._styles[identifier] = style
            waveform, _ = await asyncio.to_thread(
                self._tts.synthesize,
                text,
                style,
                8,
                speed,
                None,
                0.3,
                "fr",
                False,
            )
        samples = np.asarray(waveform, dtype=np.float32)
        if samples.ndim > 1:
            samples = samples.squeeze()
        return AudioClip(
            pcm=samples_to_pcm16(samples),
            sample_rate=44100,
            latency_ms=(time.perf_counter() - started) * 1000,
            engine=self.id,
            voice=identifier,
        )

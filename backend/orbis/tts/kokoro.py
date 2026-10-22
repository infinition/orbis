"""Synthèse vocale avec Kokoro."""

from __future__ import annotations

import asyncio
import importlib.util
import time

from ..config import KOKORO_DIR
from .base import AudioClip, TTSEngine, TTSVoice, samples_to_pcm16

MODEL_FILE = "kokoro-v1.0.onnx"
VOICES_FILE = "voices-v1.0.bin"
FRENCH_VOICES = (("ff_siwis", "Siwis", "female"),)


class KokoroEngine(TTSEngine):
    id = "kokoro"
    label = "Kokoro"

    def __init__(self) -> None:
        super().__init__()
        self._kokoro = None
        self._lock = asyncio.Lock()
        if importlib.util.find_spec("kokoro_onnx") is None:
            self.reason = "kokoro_missing"
        elif not (KOKORO_DIR / MODEL_FILE).exists() or not (KOKORO_DIR / VOICES_FILE).exists():
            self.reason = "model_missing"

    async def list_voices(self) -> list[TTSVoice]:
        return [
            TTSVoice(
                id=identifier,
                name=name,
                locale="fr_FR",
                engine=self.id,
                gender=gender,
                quality="medium",
                sample_rate=24000,
            )
            for identifier, name, gender in FRENCH_VOICES
        ]

    async def default_voice_id(self) -> str | None:
        return FRENCH_VOICES[0][0]

    def _load(self):
        from kokoro_onnx import Kokoro

        return Kokoro(str(KOKORO_DIR / MODEL_FILE), str(KOKORO_DIR / VOICES_FILE))

    async def _ensure_loaded(self) -> None:
        if self._kokoro is not None:
            return
        self._kokoro = await asyncio.to_thread(self._load)

    async def synthesize(self, text: str, voice_id: str, speed: float = 1.0) -> AudioClip:
        if self.reason:
            raise RuntimeError(self.reason)
        identifier = voice_id if voice_id in {voice[0] for voice in FRENCH_VOICES} else "ff_siwis"
        started = time.perf_counter()
        async with self._semaphore, self._lock:
            await self._ensure_loaded()
            assert self._kokoro is not None
            audio, sample_rate = await asyncio.to_thread(
                self._kokoro.create,
                text=text,
                voice=identifier,
                speed=speed,
                lang="fr-fr",
            )
        return AudioClip(
            pcm=samples_to_pcm16(audio),
            sample_rate=int(sample_rate),
            latency_ms=(time.perf_counter() - started) * 1000,
            engine=self.id,
            voice=identifier,
        )

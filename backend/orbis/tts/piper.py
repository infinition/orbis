"""Synthèse vocale avec Piper."""

from __future__ import annotations

import asyncio
import importlib.util
import json
import time
from pathlib import Path

from ..config import PIPER_DIR
from .base import AudioClip, TTSEngine, TTSVoice

LABELS = {
    "fr_FR-siwis-medium": ("Siwis", "female"),
    "fr_FR-tom-medium": ("Tom", "male"),
}
PREFERRED = ("fr_FR-siwis-medium", "fr_FR-tom-medium")


class PiperEngine(TTSEngine):
    id = "piper"
    label = "Piper"

    def __init__(self) -> None:
        super().__init__()
        self._models: dict[str, Path] | None = None
        self._voices: list[TTSVoice] | None = None
        self._loaded: dict[str, object] = {}
        self._lock = asyncio.Lock()
        if importlib.util.find_spec("piper") is None:
            self.reason = "piper_missing"

    def _discover(self) -> dict[str, Path]:
        if self._models is not None:
            return self._models
        models: dict[str, Path] = {}
        for path in sorted(PIPER_DIR.glob("*.onnx")):
            models[path.stem] = path
        self._models = models
        if not self.reason and not models:
            self.reason = "no_voice_model"
        return models

    def _read_config(self, model: Path) -> dict:
        config_path = Path(f"{model}.json")
        if not config_path.exists():
            return {}
        try:
            return json.loads(config_path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError):
            return {}

    async def list_voices(self) -> list[TTSVoice]:
        if self._voices is not None:
            return self._voices
        models = self._discover()
        voices: list[TTSVoice] = []
        for identifier, path in models.items():
            config = self._read_config(path)
            sample_rate = config.get("audio", {}).get("sample_rate")
            label, gender = LABELS.get(identifier, (identifier, None))
            voices.append(
                TTSVoice(
                    id=identifier,
                    name=label,
                    locale="fr_FR",
                    engine=self.id,
                    gender=gender,
                    quality="medium",
                    sample_rate=sample_rate,
                )
            )
        voices.sort(key=lambda voice: PREFERRED.index(voice.id) if voice.id in PREFERRED else 99)
        self._voices = voices
        return voices

    async def default_voice_id(self) -> str | None:
        voices = await self.list_voices()
        return voices[0].id if voices else None

    def _load(self, model: Path):
        from piper import PiperVoice

        return PiperVoice.load(model)

    def _synthesize(self, voice, text: str, length_scale: float) -> tuple[bytes, int]:
        from piper import SynthesisConfig

        config = SynthesisConfig(length_scale=length_scale)
        chunks = list(voice.synthesize(text, syn_config=config))
        if not chunks:
            raise RuntimeError("piper_empty")
        pcm = b"".join(chunk.audio_int16_bytes for chunk in chunks)
        return pcm, int(chunks[0].sample_rate)

    async def synthesize(self, text: str, voice_id: str, speed: float = 1.0) -> AudioClip:
        models = self._discover()
        if self.reason:
            raise RuntimeError(self.reason)
        model = models.get(voice_id)
        if model is None:
            voice_id = await self.default_voice_id() or ""
            model = models.get(voice_id)
        if model is None:
            raise RuntimeError("no_voice_model")

        started = time.perf_counter()
        async with self._semaphore, self._lock:
            voice = self._loaded.get(voice_id)
            if voice is None:
                try:
                    voice = await asyncio.to_thread(self._load, model)
                except Exception as error:
                    raise RuntimeError("piper_load_failed") from error
                self._loaded[voice_id] = voice
            try:
                pcm, sample_rate = await asyncio.to_thread(
                    self._synthesize, voice, text, 1.0 / max(0.5, speed)
                )
            except Exception as error:
                raise RuntimeError(f"piper_failed: {error}") from error

        return AudioClip(
            pcm=pcm,
            sample_rate=sample_rate,
            latency_ms=(time.perf_counter() - started) * 1000,
            engine=self.id,
            voice=voice_id,
        )

    async def close(self) -> None:
        self._loaded.clear()

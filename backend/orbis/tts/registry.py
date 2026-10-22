"""Registre des moteurs de synthèse disponibles."""

from __future__ import annotations

import asyncio

from ..config import get_settings
from .apple import AppleSayEngine
from .base import AudioClip, TTSEngine, TTSVoice
from .kokoro import KokoroEngine
from .piper import PiperEngine
from .supertonic import SupertonicEngine
from .voicebox import VoiceboxEngine


class VoiceUnavailable(RuntimeError):
    def __init__(self, code: str) -> None:
        super().__init__(code)
        self.code = code


class TTSRegistry:
    def __init__(self) -> None:
        self.engines: list[TTSEngine] = [
            AppleSayEngine(),
            PiperEngine(),
            KokoroEngine(),
            SupertonicEngine(),
            VoiceboxEngine(),
        ]
        self._by_id = {engine.id: engine for engine in self.engines}
        self._catalog: list[tuple[TTSEngine, list[TTSVoice]]] | None = None
        self._lock = asyncio.Lock()

    async def catalog(self, refresh: bool = False) -> list[tuple[TTSEngine, list[TTSVoice]]]:
        async with self._lock:
            if self._catalog is not None and not refresh:
                for index, (engine, _) in enumerate(self._catalog):
                    if not getattr(engine, "volatile", False):
                        continue
                    try:
                        voices = await engine.list_voices()
                    except Exception:
                        engine.reason = engine.reason or "load_failed"
                        voices = []
                    self._catalog[index] = (engine, voices)
                return self._catalog
            entries: list[tuple[TTSEngine, list[TTSVoice]]] = []
            for engine in self.engines:
                try:
                    voices = await engine.list_voices()
                except Exception:
                    engine.reason = engine.reason or "load_failed"
                    voices = []
                entries.append((engine, voices))
            self._catalog = entries
            return entries

    async def voices(self, refresh: bool = False) -> list[TTSVoice]:
        catalog = await self.catalog(refresh=refresh)
        return [voice for engine, voices in catalog if engine.available for voice in voices]

    async def engine_statuses(self) -> list[dict]:
        catalog = await self.catalog()
        return [
            {**engine.status(), "voices": len(voices)} for engine, voices in catalog
        ]

    async def default_selection(self) -> tuple[TTSEngine, str]:
        catalog = await self.catalog()
        settings = get_settings().tts
        engine = self._by_id.get(settings.engine)
        if engine is not None and engine.available:
            voices = next(
                (voices for candidate, voices in catalog if candidate is engine), []
            )
            if voices:
                identifiers = {voice.id for voice in voices}
                voice = settings.voice if settings.voice in identifiers else None
                if voice is None:
                    voice = await engine.default_voice_id()
                if voice:
                    return engine, voice

        for candidate, voices in catalog:
            if not candidate.available or not voices:
                continue
            voice = await candidate.default_voice_id() or voices[0].id
            return candidate, voice
        raise VoiceUnavailable("no_engine")

    async def resolve(
        self, engine_id: str | None, voice_id: str | None
    ) -> tuple[TTSEngine, str]:
        catalog = await self.catalog()
        if engine_id:
            engine = self._by_id.get(engine_id)
            if engine is None:
                raise VoiceUnavailable("unknown_engine")
            if not engine.available:
                raise VoiceUnavailable(engine.reason or "engine_unavailable")
            voices = next((voices for candidate, voices in catalog if candidate is engine), [])
            identifiers = {voice.id for voice in voices}
            if voice_id and voice_id in identifiers:
                return engine, voice_id
            default = await engine.default_voice_id()
            if default:
                return engine, default
            raise VoiceUnavailable("no_voice")
        return await self.default_selection()

    async def synthesize(
        self,
        text: str,
        engine_id: str | None = None,
        voice_id: str | None = None,
        speed: float = 1.0,
    ) -> AudioClip:
        engine, voice = await self.resolve(engine_id, voice_id)
        try:
            return await engine.synthesize(text, voice, speed)
        except RuntimeError as error:
            raise VoiceUnavailable(str(error)) from error

    async def close(self) -> None:
        for engine in self.engines:
            await engine.close()


_registry: TTSRegistry | None = None


def get_registry() -> TTSRegistry:
    global _registry
    if _registry is None:
        _registry = TTSRegistry()
    return _registry

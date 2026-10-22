"""Synthèse vocale avec les profils de l'application Voicebox."""

from __future__ import annotations

import asyncio
import io
import os
import time

import httpx
import numpy as np
import soundfile as sf

from .base import AudioClip, TTSEngine, TTSVoice

DEFAULT_URL = "http://127.0.0.1:17493"
CACHE_SECONDS = 10.0


class VoiceboxEngine(TTSEngine):
    id = "voicebox"
    label = "Voicebox"
    volatile = True

    def __init__(self) -> None:
        super().__init__()
        self._semaphore = asyncio.Semaphore(1)
        self.base_url = os.environ.get("ORBIS_VOICEBOX_URL", DEFAULT_URL).rstrip("/")
        self._client: httpx.AsyncClient | None = None
        self._voices: list[TTSVoice] = []
        self._profiles: dict[str, dict] = {}
        self._loaded_at = 0.0

    def _http(self) -> httpx.AsyncClient:
        if self._client is None:
            self._client = httpx.AsyncClient(
                base_url=self.base_url,
                timeout=httpx.Timeout(180.0, connect=2.0),
            )
        return self._client

    async def list_voices(self) -> list[TTSVoice]:
        now = time.monotonic()
        if self._voices and now - self._loaded_at < CACHE_SECONDS:
            return self._voices
        try:
            response = await self._http().get("/profiles")
            response.raise_for_status()
            profiles = response.json()
        except (httpx.HTTPError, ValueError):
            self.reason = "voicebox_unavailable"
            self._voices = []
            self._profiles = {}
            self._loaded_at = now
            return []

        voices: list[TTSVoice] = []
        mapping: dict[str, dict] = {}
        for profile in profiles if isinstance(profiles, list) else []:
            if not isinstance(profile, dict):
                continue
            language = str(profile.get("language") or "")
            if language and not language.startswith("fr"):
                continue
            identifier = str(profile.get("id") or "")
            if not identifier:
                continue
            mapping[identifier] = profile
            voices.append(
                TTSVoice(
                    id=identifier,
                    name=str(profile.get("name") or identifier),
                    locale="fr_FR" if language.startswith("fr") else language,
                    engine=self.id,
                    quality=str(profile.get("default_engine") or ""),
                )
            )
        self._voices = voices
        self._profiles = mapping
        self._loaded_at = now
        self.reason = None
        return voices

    async def default_voice_id(self) -> str | None:
        voices = await self.list_voices()
        return voices[0].id if voices else None

    async def synthesize(
        self, text: str, voice_id: str, speed: float = 1.0
    ) -> AudioClip:
        voices = await self.list_voices()
        profile = self._profiles.get(voice_id)
        if profile is None:
            if not voices:
                raise RuntimeError(self.reason or "no_french_voice")
            profile = self._profiles[voices[0].id]
            voice_id = voices[0].id

        language = str(profile.get("language") or "fr")
        payload: dict = {
            "profile_id": voice_id,
            "text": text,
            "language": language if language.startswith("fr") else "fr",
            "normalize": True,
        }
        engine = profile.get("default_engine")
        if engine:
            payload["engine"] = engine

        started = time.perf_counter()
        async with self._semaphore:
            try:
                response = await self._http().post("/generate/stream", json=payload)
                response.raise_for_status()
            except httpx.HTTPStatusError as error:
                status = error.response.status_code
                raise RuntimeError(f"voicebox_http_{status}") from error
            except httpx.HTTPError as error:
                raise RuntimeError("voicebox_unavailable") from error

        try:
            data, sample_rate = sf.read(
                io.BytesIO(response.content), dtype="int16", always_2d=True
            )
        except Exception as error:
            raise RuntimeError("voicebox_invalid_audio") from error

        mono = data.mean(axis=1).astype(np.int16)
        pcm = np.ascontiguousarray(mono, dtype="<i2").tobytes()
        return AudioClip(
            pcm=pcm,
            sample_rate=int(sample_rate),
            latency_ms=(time.perf_counter() - started) * 1000,
            engine=self.id,
            voice=voice_id,
            metadata={"profile": profile.get("name")},
        )

    async def close(self) -> None:
        if self._client is not None:
            await self._client.aclose()
            self._client = None

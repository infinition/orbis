"""Synthèse vocale avec les voix d'Apple."""

from __future__ import annotations

import asyncio
import re
import tempfile
import time
from pathlib import Path

import numpy as np
import soundfile as sf

from ..config import TMP_DIR
from .base import AudioClip, TTSEngine, TTSVoice

VOICE_PATTERN = re.compile(
    r"^(?P<name>.+?)\s+(?P<locale>[a-z]{2}_[A-Z]{2})\s+#\s*(?P<sample>.*)$"
)
PREFERRED = ("Thomas", "Flo", "Jacques", "Eddy", "Sandy")


class AppleSayEngine(TTSEngine):
    id = "apple"
    label = "Apple"

    def __init__(self) -> None:
        super().__init__()
        self._voices: list[TTSVoice] | None = None

    async def _load_voices(self) -> list[TTSVoice]:
        if self._voices is not None:
            return self._voices
        try:
            process = await asyncio.create_subprocess_exec(
                "say",
                "-v",
                "?",
                stdout=asyncio.subprocess.PIPE,
                stderr=asyncio.subprocess.DEVNULL,
            )
            stdout, _ = await asyncio.wait_for(process.communicate(), timeout=10)
        except (OSError, asyncio.TimeoutError):
            self.reason = "say_unavailable"
            self._voices = []
            return []

        grouped: dict[str, TTSVoice] = {}
        for line in stdout.decode("utf-8", "replace").splitlines():
            match = VOICE_PATTERN.match(line.strip())
            if not match:
                continue
            display = match.group("name").strip()
            locale = match.group("locale")
            if not locale.startswith("fr"):
                continue
            short = display.split(" (")[0].strip()
            existing = grouped.get(short)
            if existing is not None and existing.locale == "fr_FR":
                continue
            grouped[short] = TTSVoice(
                id=display,
                name=short,
                locale=locale,
                engine=self.id,
                sample_rate=24000,
            )
        voices = sorted(grouped.values(), key=lambda voice: voice.name.casefold())
        if not voices:
            self.reason = "no_french_voice"
        self._voices = voices
        return voices

    async def list_voices(self) -> list[TTSVoice]:
        return await self._load_voices()

    async def default_voice_id(self) -> str | None:
        voices = await self._load_voices()
        by_name = {voice.name: voice.id for voice in voices}
        for name in PREFERRED:
            if name in by_name:
                return by_name[name]
        return voices[0].id if voices else None

    async def synthesize(self, text: str, voice_id: str, speed: float = 1.0) -> AudioClip:
        voices = await self._load_voices()
        known = {voice.id for voice in voices}
        voice = voice_id if voice_id in known else await self.default_voice_id()
        if not voice:
            raise RuntimeError("no_french_voice")

        rate = max(90, min(400, int(175 * speed)))
        started = time.perf_counter()
        with tempfile.NamedTemporaryFile(dir=TMP_DIR, suffix=".wav", delete=False) as handle:
            path = Path(handle.name)
        try:
            async with self._semaphore:
                process = await asyncio.create_subprocess_exec(
                    "say",
                    "-v",
                    voice,
                    "-r",
                    str(rate),
                    "-f",
                    "-",
                    "-o",
                    str(path),
                    "--file-format=WAVE",
                    "--data-format=LEI16@24000",
                    stdin=asyncio.subprocess.PIPE,
                    stdout=asyncio.subprocess.DEVNULL,
                    stderr=asyncio.subprocess.PIPE,
                )
                try:
                    _, stderr = await asyncio.wait_for(
                        process.communicate(text.encode("utf-8")), timeout=45
                    )
                except asyncio.TimeoutError:
                    process.kill()
                    await process.wait()
                    raise RuntimeError("say_timeout") from None
                if process.returncode != 0:
                    raise RuntimeError(stderr.decode("utf-8", "replace").strip() or "say_failed")

            data, sample_rate = sf.read(path, dtype="int16", always_2d=True)
        finally:
            path.unlink(missing_ok=True)

        mono = data.mean(axis=1).astype(np.int16)
        pcm = np.ascontiguousarray(mono, dtype="<i2").tobytes()
        return AudioClip(
            pcm=pcm,
            sample_rate=int(sample_rate),
            latency_ms=(time.perf_counter() - started) * 1000,
            engine=self.id,
            voice=voice,
        )

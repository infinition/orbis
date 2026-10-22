import io
import json

import httpx
import numpy as np
import soundfile as sf

from orbis.tts.voicebox import VoiceboxEngine

PROFILES = [
    {
        "id": "profile-fr",
        "name": "Ma voix",
        "language": "fr",
        "default_engine": "qwen",
    },
    {
        "id": "profile-en",
        "name": "English voice",
        "language": "en",
        "default_engine": "qwen",
    },
]


def wav_bytes() -> bytes:
    samples = np.zeros(2400, dtype=np.int16)
    buffer = io.BytesIO()
    sf.write(buffer, samples, 24000, format="WAV", subtype="PCM_16")
    return buffer.getvalue()


def make_engine(handler) -> VoiceboxEngine:
    engine = VoiceboxEngine()
    engine._client = httpx.AsyncClient(
        base_url="http://voicebox.test",
        transport=httpx.MockTransport(handler),
    )
    return engine


async def test_voicebox_lists_french_profiles() -> None:
    async def handler(request: httpx.Request) -> httpx.Response:
        assert request.url.path == "/profiles"
        return httpx.Response(200, json=PROFILES)

    engine = make_engine(handler)
    voices = await engine.list_voices()
    assert [voice.id for voice in voices] == ["profile-fr"]
    assert voices[0].name == "Ma voix"
    assert engine.available
    await engine.close()


async def test_voicebox_synthesizes_profile() -> None:
    captured: dict = {}
    audio = wav_bytes()

    async def handler(request: httpx.Request) -> httpx.Response:
        if request.url.path == "/profiles":
            return httpx.Response(200, json=PROFILES)
        assert request.url.path == "/generate/stream"
        captured.update(json.loads(request.content))
        return httpx.Response(200, content=audio, headers={"content-type": "audio/wav"})

    engine = make_engine(handler)
    clip = await engine.synthesize("Bonjour", "profile-fr")
    assert captured == {
        "profile_id": "profile-fr",
        "text": "Bonjour",
        "language": "fr",
        "normalize": True,
        "engine": "qwen",
    }
    assert clip.sample_rate == 24000
    assert clip.pcm == b"\x00" * 4800
    assert clip.engine == "voicebox"
    await engine.close()


async def test_voicebox_reports_unavailable_server() -> None:
    async def handler(request: httpx.Request) -> httpx.Response:
        raise httpx.ConnectError("refused", request=request)

    engine = make_engine(handler)
    assert await engine.list_voices() == []
    assert engine.reason == "voicebox_unavailable"
    assert not engine.available
    await engine.close()

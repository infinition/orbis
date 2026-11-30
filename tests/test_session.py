import json

import pytest

from orbis import config
from orbis.audio import FRAME_BYTES
from orbis.ws import ConversationSession


class FakeSocket:
    def __init__(self) -> None:
        self.events: list[dict] = []

    async def send_text(self, raw: str) -> None:
        self.events.append(raw)

    async def send_bytes(self, payload: bytes) -> None:
        pass


class FakeSTT:
    def __init__(self, text: str) -> None:
        self.text = text

    async def commit(self, turn: int) -> str:
        return self.text


class FakeSpeechClient:
    def __init__(self) -> None:
        self.frames: list[bytes] = []
        self.begun = 0

    async def begin(self, turn: int) -> None:
        self.begun = turn

    async def feed(self, pcm: bytes) -> None:
        self.frames.append(pcm)

    async def commit(self, turn: int) -> str:
        return ""

    async def cancel(self, turn: int) -> None:
        pass

    async def close(self) -> None:
        pass


class FakeWake:
    def __init__(self) -> None:
        self.hits = 0
        self.resets = 0

    def process(self, frame: bytes) -> bool:
        self.hits += 1
        return self.hits == 1

    def reset(self) -> None:
        self.resets += 1


@pytest.fixture
def wake_settings(monkeypatch):
    settings = config.Settings()
    settings.stt.wake_enabled = True
    settings.stt.wake_word = "Orbis"
    monkeypatch.setattr(config, "_settings", settings)
    yield settings
    config._settings = None


async def make_session(monkeypatch) -> tuple[ConversationSession, list[str]]:
    session = ConversationSession(FakeSocket())
    spoken: list[str] = []

    async def run_turn(turn, source, stt_ms=0.0):
        spoken.append(session.history[-1]["content"])

    monkeypatch.setattr(session, "run_turn", run_turn)
    return session, spoken


async def test_wake_word_opens_one_command_window(
    wake_settings, monkeypatch
) -> None:
    session, spoken = await make_session(monkeypatch)

    session.open_session()
    session._wake_cue_turn = 1
    session._stt = FakeSTT("Orbis")
    await session.finish_stt(1)
    assert session.session_active()
    assert spoken == []

    session._stt = FakeSTT("Quelle heure est-il ?")
    await session.finish_stt(2)
    assert spoken == ["Quelle heure est-il ?"]
    assert not session.session_active()


async def test_unconfirmed_wake_is_ignored(wake_settings, monkeypatch) -> None:
    session, spoken = await make_session(monkeypatch)
    session.open_session()
    session._wake_cue_turn = 1
    session._stt = FakeSTT("Quelle heure est-il ?")
    await session.finish_stt(1)

    assert spoken == []
    assert not session.session_active()
    assert session._state == "listening"


async def test_wake_word_and_question_in_one_phrase(
    wake_settings, monkeypatch
) -> None:
    session, spoken = await make_session(monkeypatch)
    session.open_session()
    session._stt = FakeSTT("Orbis, quelle heure est-il ?")
    await session.finish_stt(1)
    assert spoken == ["quelle heure est-il ?"]
    assert not session.session_active()


async def test_mic_start_arms_the_local_detector(wake_settings, monkeypatch) -> None:
    session, _ = await make_session(monkeypatch)
    wake = FakeWake()
    stt_calls: list[bool] = []

    async def ensure_wake():
        return wake

    async def ensure_stt():
        stt_calls.append(True)
        return None

    monkeypatch.setattr(session, "ensure_wake", ensure_wake)
    monkeypatch.setattr(session, "ensure_stt", ensure_stt)
    await session.start_listening()
    assert session._audio_active
    assert not session.session_active()
    assert stt_calls == []
    assert session._state == "listening"
    assert wake.resets == 1

    await session.stop_listening()
    assert not session._audio_active


async def test_acoustic_wake_starts_stt_with_preroll(
    wake_settings, monkeypatch
) -> None:
    session, _ = await make_session(monkeypatch)
    wake = FakeWake()
    client = FakeSpeechClient()

    async def ensure_wake():
        session._wake = wake
        return wake

    async def ensure_stt():
        return client

    monkeypatch.setattr(session, "ensure_wake", ensure_wake)
    monkeypatch.setattr(session, "ensure_stt", ensure_stt)
    await session.start_listening()
    await session.on_frame(b"\x00\x01" * (FRAME_BYTES // 2))

    assert client.begun == 1
    assert client.frames
    assert session._stt_turn == 1
    assert session.session_active()
    events = [json.loads(raw) for raw in session.ws.events]
    assert any(event.get("type") == "wake" for event in events)

    session.cancel_command()
    await session.stop_listening()


async def test_reply_waits_for_playback_before_followup(
    wake_settings, monkeypatch
) -> None:
    session, spoken = await make_session(monkeypatch)
    session._audio_active = True
    session._reply_turn = 1

    await session.finish_voice_turn()

    assert session._audio_active
    assert not session.session_active()
    assert session._state == "listening"

    await session.on_playback_end(1)
    assert session.session_active()

    session._stt = FakeSTT("Et demain ?")
    await session.finish_stt(2)
    assert spoken == ["Et demain ?"]
    assert not session.session_active()


async def test_playback_end_from_another_turn_is_ignored(
    wake_settings, monkeypatch
) -> None:
    session, _ = await make_session(monkeypatch)
    session._audio_active = True
    session._reply_turn = 1
    await session.finish_voice_turn()

    await session.on_playback_end(2)

    assert not session.session_active()


async def test_barge_in_starts_a_turn_without_the_wake_word(
    wake_settings, monkeypatch
) -> None:
    session, _ = await make_session(monkeypatch)
    client = FakeSpeechClient()

    async def ensure_stt():
        return client

    monkeypatch.setattr(session, "ensure_stt", ensure_stt)
    session._audio_active = True
    session._processing = True

    await session.interrupt(listen=True)

    assert not session._processing
    assert session._stt_turn
    assert client.begun == session._stt_turn
    assert session.session_active()
    assert session._state == "listening"

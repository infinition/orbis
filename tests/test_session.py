import asyncio
import json
import time

import pytest

from orbis import config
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


@pytest.fixture
def wake_settings(monkeypatch):
    settings = config.Settings()
    settings.stt.wake_enabled = True
    settings.stt.wake_word = "Elio"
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

    session._stt = FakeSTT("Elio")
    await session.finish_stt(1)
    assert session.session_active()
    assert spoken == []

    session._stt = FakeSTT("Quelle heure est-il ?")
    await session.finish_stt(2)
    assert spoken == ["Quelle heure est-il ?"]
    assert not session.session_active()

    session._stt = FakeSTT("Et demain ?")
    await session.finish_stt(3)
    assert spoken == ["Quelle heure est-il ?"]
    assert not session.session_active()


async def test_wake_word_and_question_in_one_phrase(
    wake_settings, monkeypatch
) -> None:
    session, spoken = await make_session(monkeypatch)
    session._stt = FakeSTT("Elio, quelle heure est-il ?")
    await session.finish_stt(1)
    assert spoken == ["quelle heure est-il ?"]
    assert not session.session_active()


async def test_expired_session_requires_the_wake_word(
    wake_settings, monkeypatch
) -> None:
    session, spoken = await make_session(monkeypatch)
    session.open_session()
    session._session_until = time.monotonic() - 1

    session._stt = FakeSTT("Quelle heure est-il ?")
    await session.finish_stt(1)
    assert spoken == []
    assert not session.session_active()

    session._stt = FakeSTT("Elio")
    await session.finish_stt(2)
    assert session.session_active()


async def test_mic_start_waits_for_the_wake_word(wake_settings, monkeypatch) -> None:
    session, spoken = await make_session(monkeypatch)

    async def noop() -> None:
        return None

    monkeypatch.setattr(session, "ensure_stt", noop)
    await session.start_listening()
    assert session._audio_active
    assert not session.session_active()

    session._stt = FakeSTT("Quelle heure est-il ?")
    await session.finish_stt(1)
    assert spoken == []
    assert not session.session_active()

    await session.stop_listening()
    assert not session._audio_active


async def test_idle_timeout_stops_the_microphone(wake_settings, monkeypatch) -> None:
    session, _ = await make_session(monkeypatch)
    session._audio_active = True

    session.schedule_sleep(0.01)
    await asyncio.sleep(0.05)

    assert not session._audio_active
    events = [json.loads(raw) for raw in session.ws.events]
    assert any(event.get("type") == "sleep" for event in events)
    assert session._state == "idle"

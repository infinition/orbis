"""Conversation temps réel sur WebSocket."""

from __future__ import annotations

import asyncio
import contextlib
import json
import logging
import struct
import time
from collections import deque
from typing import Any

from starlette.websockets import WebSocket, WebSocketDisconnect

from .audio import (
    FRAME_BYTES,
    OUTPUT_RATE,
    SAMPLE_RATE,
    Endpointer,
    resample_pcm16,
)
from .config import get_settings, load_prompt
from .llm import LLMError, get_llm
from .speech import ReasoningFilter, SentenceChunker, strip_wake
from .stt import SpeechClient, SpeechError
from .tts.registry import VoiceUnavailable, get_registry
from .wake import WakeModelError, WakeSpotter

logger = logging.getLogger(__name__)

AUDIO_HEADER = struct.Struct(">BI")
AUDIO_TYPE = 2
PREROLL_FRAMES = 80
HISTORY_LIMIT = 16
WAKE_COMMAND_SECONDS = 8.0
WAKE_COMMAND_MAX_SECONDS = 15.0
WAKE_IDLE_SECONDS = 30.0


class ConversationSession:
    """Une conversation par onglet ou appareil connecté."""

    def __init__(self, websocket: WebSocket) -> None:
        settings = get_settings()
        self.ws = websocket
        self.language = settings.conversation.language
        self.locale = settings.stt.locale
        self.history: list[dict[str, str]] = []
        self._send_lock = asyncio.Lock()
        self._turn = 0
        self._current: asyncio.Task | None = None
        self._stt: SpeechClient | None = None
        self._stt_ready: asyncio.Task | None = None
        self._stt_error: str | None = None
        self._stt_turn = 0
        self._stt_ended = 0.0
        self._wake: WakeSpotter | None = None
        self._wake_error: str | None = None
        self._wake_cue_turn = 0
        self._session_open = False
        self._session_until = 0.0
        self._sleep_task: asyncio.Task | None = None
        self._command_task: asyncio.Task | None = None
        self._endpointer = Endpointer(sensitivity=settings.stt.vad_sensitivity)
        self._preroll: deque[bytes] = deque(maxlen=PREROLL_FRAMES)
        self._pcm_buffer = bytearray()
        self._audio_active = False
        self._processing = False
        self._audio_begun = False
        self._tts_error_sent = False
        self._seq = 0
        self._closed = False
        self._state = ""
        self._state_turn: int | None = None

    async def run(self) -> None:
        await self.send_json(
            {
                "type": "ready",
                "sample_rate": SAMPLE_RATE,
                "tts_sample_rate": OUTPUT_RATE,
            }
        )
        await self.set_state("idle")
        try:
            while True:
                message = await self.ws.receive()
                if message["type"] == "websocket.disconnect":
                    break
                payload = message.get("bytes")
                if payload is not None:
                    await self.on_audio(payload)
                    continue
                raw = message.get("text")
                if raw:
                    await self.on_json(raw)
        except WebSocketDisconnect:
            pass
        except (RuntimeError, ConnectionError):
            pass
        finally:
            await self.cleanup()

    async def on_json(self, raw: str) -> None:
        try:
            event = json.loads(raw)
        except json.JSONDecodeError:
            return
        if not isinstance(event, dict):
            return
        kind = event.get("type")
        if kind == "text":
            text = str(event.get("text") or "").strip()
            if text:
                await self.start_text_turn(text)
        elif kind == "start":
            await self.start_listening()
        elif kind == "stop":
            await self.stop_listening()
        elif kind == "interrupt":
            await self.interrupt()
        elif kind == "config":
            language = event.get("language")
            if language in {"fr", "en"}:
                self.language = language
        elif kind == "ping":
            await self.send_json({"type": "pong"})

    async def start_listening(self) -> None:
        logger.info("Micro actif")
        self._audio_active = True
        self.close_session()
        self.cancel_command()
        self._pcm_buffer.clear()
        self._preroll.clear()
        self.reset_endpointer()
        if get_settings().stt.wake_enabled:
            self._wake_error = None
            wake = await self.ensure_wake()
            if wake is None:
                self._audio_active = False
                await self.set_state("idle")
                return
            wake.reset()
            if not self.busy():
                await self.set_state("listening")
            self.schedule_sleep(WAKE_IDLE_SECONDS)
            return
        await self.ensure_stt()
        if not self.busy():
            await self.set_state("listening")

    async def stop_listening(self) -> None:
        logger.info("Micro arrêté")
        self._audio_active = False
        self.cancel_sleep()
        self.cancel_command()
        self.close_session()
        self._pcm_buffer.clear()
        self._preroll.clear()
        self.reset_wake()
        if self._stt_turn:
            await self.cancel_stt()
        if not self.busy():
            await self.set_state("idle")

    async def interrupt(self) -> None:
        await self.cancel_current()
        if self._stt_turn:
            await self.cancel_stt()
        self._processing = False
        self.cancel_command()
        self.reset_endpointer()
        await self.send_json({"type": "audio_end", "turn_id": self._turn})
        if self._audio_active:
            if get_settings().stt.wake_enabled:
                self.close_session()
                self.reset_wake()
                self.schedule_sleep(WAKE_IDLE_SECONDS)
            await self.set_state("listening")
        else:
            await self.set_state("idle")

    async def ensure_wake(self) -> WakeSpotter | None:
        if self._wake is not None:
            return self._wake
        try:
            self._wake = WakeSpotter()
        except WakeModelError as error:
            self._wake_error = error.code
            logger.error("Détecteur de mot d'éveil indisponible: %s", error.code)
            await self.send_error(error.code)
            return None
        self._wake_error = None
        return self._wake

    def reset_wake(self) -> None:
        if self._wake is not None:
            self._wake.reset()

    def schedule_command(self, seconds: float) -> None:
        self.cancel_command()
        if not self._audio_active or self._closed:
            return
        self._command_task = asyncio.create_task(self._command_after(seconds))

    def cancel_command(self) -> None:
        task = self._command_task
        self._command_task = None
        if task is not None and not task.done():
            task.cancel()

    async def _command_after(self, seconds: float) -> None:
        try:
            await asyncio.sleep(seconds)
        except asyncio.CancelledError:
            return
        self._command_task = None
        if self._closed or not self._stt_turn or self._processing:
            return
        if self._endpointer.speaking:
            self.schedule_command(5.0)
            return
        logger.info("Fin de la fenêtre de commande")
        self.end_stt()

    # Session vocale ------------------------------------------------------

    def open_session(self) -> None:
        self._session_open = True
        self._session_until = time.monotonic() + WAKE_COMMAND_SECONDS

    def close_session(self) -> None:
        self._session_open = False
        self._session_until = 0.0

    def session_active(self) -> bool:
        if not self._session_open:
            return False
        if time.monotonic() < self._session_until:
            return True
        self.close_session()
        logger.info("Session vocale expirée")
        return False

    def schedule_sleep(self, seconds: float) -> None:
        self.cancel_sleep()
        if not self._audio_active or self._closed:
            return
        self._sleep_task = asyncio.create_task(self._sleep_after(seconds))

    def cancel_sleep(self) -> None:
        task = self._sleep_task
        self._sleep_task = None
        if task is not None and not task.done():
            task.cancel()

    async def _sleep_after(self, seconds: float) -> None:
        try:
            await asyncio.sleep(seconds)
        except asyncio.CancelledError:
            return
        self._sleep_task = None
        if self._closed or not self._audio_active:
            return
        if self.busy() or self._processing or self._stt_turn:
            self.schedule_sleep(5.0)
            return
        logger.info("Veille inactive, micro coupé")
        self._audio_active = False
        self.cancel_command()
        self.close_session()
        self._pcm_buffer.clear()
        self._preroll.clear()
        self.reset_endpointer()
        self.reset_wake()
        await self.send_json({"type": "sleep", "turn_id": self._turn})
        await self.set_state("idle")

    # STT -----------------------------------------------------------------

    async def ensure_stt(self) -> SpeechClient | None:
        if self._stt is not None:
            return self._stt
        if self._stt_ready is None or self._stt_ready.done():
            self._stt_error = None
            self._stt_ready = asyncio.create_task(self._prewarm())
        await asyncio.shield(self._stt_ready)
        return self._stt

    async def _prewarm(self) -> None:
        client = SpeechClient(
            locale=self.locale,
            on_partial=self.on_partial,
        )
        try:
            await client.start()
        except SpeechError as error:
            self._stt_error = error.code
            await client.close()
            await self.send_error(error.code)
            return
        self._stt = client

    async def on_partial(self, text: str) -> None:
        if not self._stt_turn:
            return
        await self.send_json(
            {"type": "partial", "turn_id": self._stt_turn, "text": text}
        )

    async def on_audio(self, payload: bytes) -> None:
        if not self._audio_active or self._processing:
            return
        self._pcm_buffer.extend(payload)
        while len(self._pcm_buffer) >= FRAME_BYTES:
            frame = bytes(self._pcm_buffer[:FRAME_BYTES])
            del self._pcm_buffer[:FRAME_BYTES]
            await self.on_frame(frame)

    async def on_frame(self, frame: bytes) -> None:
        settings = get_settings()
        if (
            settings.stt.wake_enabled
            and not self._stt_turn
            and not self.session_active()
        ):
            self._preroll.append(frame)
            if self._wake is None:
                if self._wake_error is not None:
                    return
                await self.ensure_wake()
            if self._wake is not None and self._wake.process(frame):
                await self.begin_wake()
            return

        client = self._stt
        if self._stt_turn and client is not None:
            try:
                await client.feed(frame)
            except SpeechError as error:
                await self.fail_stt(error.code)
                return
        else:
            self._preroll.append(frame)

        for event in self._endpointer.process(frame):
            if event.kind == "speech_start" and not self._stt_turn:
                await self.begin_stt()
            elif event.kind == "speech_end" and self._stt_turn:
                self.end_stt()
                return

    async def begin_wake(self) -> None:
        logger.info("Mot d'éveil acoustique confirmé")
        self.open_session()
        self.cancel_sleep()
        self.reset_wake()
        await self.begin_stt()
        if not self._stt_turn:
            return
        self._wake_cue_turn = self._stt_turn
        await self.send_json({"type": "wake", "turn_id": self._stt_turn})
        self.schedule_command(WAKE_COMMAND_SECONDS)

    async def begin_stt(self) -> None:
        client = await self.ensure_stt()
        if client is None:
            self._audio_active = False
            await self.set_state("idle")
            return
        self.cancel_sleep()
        self._turn += 1
        self._stt_turn = self._turn
        logger.info("Début de parole, tour %s", self._turn)
        await self.set_state("listening", self._turn)
        try:
            await client.begin(self._stt_turn)
            for frame in self._preroll:
                await client.feed(frame)
        except SpeechError as error:
            await self.fail_stt(error.code)
            return
        self._preroll.clear()
        if get_settings().stt.wake_enabled:
            self.schedule_command(WAKE_COMMAND_MAX_SECONDS)

    def end_stt(self) -> None:
        turn = self._stt_turn
        self._stt_turn = 0
        self.cancel_command()
        self._processing = True
        self._stt_ended = time.perf_counter()
        self._current = asyncio.create_task(self.finish_stt(turn))

    async def finish_stt(self, turn: int) -> None:
        client = self._stt
        stt_ms = 0.0
        try:
            await self.set_state("thinking", turn)
            if client is None:
                raise SpeechError("speech_unavailable")
            text = await client.commit(turn)
            stt_ms = (time.perf_counter() - self._stt_ended) * 1000.0
        except SpeechError as error:
            await self.fail_stt(error.code)
            return
        except asyncio.CancelledError:
            raise
        settings = get_settings()
        logger.info("Transcription tour %s: %r", turn, text)
        if settings.stt.wake_enabled:
            matched, remainder = strip_wake(text, settings.stt.wake_word)
            if matched:
                text = remainder
            logger.info(
                "Nettoyage du mot d'éveil %r: reconnu=%s reste=%r",
                settings.stt.wake_word,
                matched,
                text,
            )
            if not matched and text.strip() and turn == self._wake_cue_turn:
                logger.info("Faux réveil acoustique ignoré")
                self._processing = False
                self.cancel_command()
                self.reset_endpointer()
                self.reset_wake()
                self.close_session()
                self._wake_cue_turn = 0
                self.schedule_sleep(WAKE_IDLE_SECONDS)
                await self.set_state("listening")
                return
            if not text.strip():
                self._processing = False
                self.reset_endpointer()
                self.reset_wake()
                self.open_session()
                self.schedule_sleep(WAKE_IDLE_SECONDS)
                if turn != self._wake_cue_turn:
                    await self.send_json({"type": "wake", "turn_id": turn})
                await self.set_state("listening")
                return
            self.close_session()
            self.reset_wake()
            self._wake_cue_turn = 0
        await self.send_json({"type": "final", "turn_id": turn, "text": text})
        if not text.strip():
            await self.finish_voice_turn()
            return
        self.history.append({"role": "user", "content": text.strip()})
        await self.run_turn(turn, source="voice", stt_ms=stt_ms)

    async def fail_stt(self, code: str) -> None:
        self._stt_turn = 0
        self._processing = False
        self.cancel_command()
        self._preroll.clear()
        self.reset_endpointer()
        self.reset_wake()
        await self.send_error(code)
        await self.set_state("idle")
        await self.reset_stt()

    async def cancel_stt(self) -> None:
        turn = self._stt_turn
        self._stt_turn = 0
        client = self._stt
        if client is not None and turn:
            await client.cancel(turn)

    async def reset_stt(self) -> None:
        client = self._stt
        self._stt = None
        if client is not None:
            await client.close()
        self._stt_ready = None
        self._stt_error = None

    # Conversation --------------------------------------------------------

    async def start_text_turn(self, text: str) -> None:
        await self.cancel_current()
        self.cancel_command()
        self.close_session()
        self._wake_cue_turn = 0
        if self._stt_turn:
            await self.cancel_stt()
        self._processing = True
        self._turn += 1
        turn = self._turn
        self.history.append({"role": "user", "content": text})
        self._current = asyncio.create_task(self.run_turn(turn, source="text"))

    def build_messages(self) -> list[dict[str, str]]:
        messages: list[dict[str, str]] = [
            {"role": "system", "content": load_prompt(self.language)}
        ]
        messages.extend(self.history[-HISTORY_LIMIT:])
        return messages

    async def run_turn(
        self,
        turn: int,
        source: str,
        stt_ms: float = 0.0,
    ) -> None:
        settings = get_settings()
        enable_tts = settings.conversation.auto_speak
        metrics: dict[str, float | None] = {
            "first_token": None,
            "first_audio": None,
        }
        parts: list[str] = []
        queue: asyncio.Queue[str | None] = asyncio.Queue()
        filter_ = ReasoningFilter()
        chunker = SentenceChunker()
        producer = asyncio.create_task(
            self.produce(
                self.build_messages(),
                filter_,
                chunker,
                queue,
                turn,
                parts,
                metrics,
            )
        )
        pending: deque[asyncio.Task] = deque()
        completed = False
        started = time.perf_counter()
        self._audio_begun = False
        self._tts_error_sent = False
        try:
            await self.set_state("thinking", turn)
            while True:
                sentence = await queue.get()
                if sentence is None:
                    break
                if not enable_tts:
                    continue
                pending.append(asyncio.create_task(self.synthesize(sentence, turn)))
                while len(pending) >= 2:
                    await self.emit_audio(turn, pending.popleft(), metrics)
            while pending:
                await self.emit_audio(turn, pending.popleft(), metrics)
            await producer
            if self._audio_begun:
                await self.send_json({"type": "audio_end", "turn_id": turn})
            reply = "".join(parts).strip()
            if reply:
                self.history.append({"role": "assistant", "content": reply})
            completed = True
            await self.send_json(
                {"type": "assistant_done", "turn_id": turn, "text": reply}
            )
            await self.send_metrics(turn, started, metrics, stt_ms)
        except asyncio.CancelledError:
            raise
        except Exception:
            logger.exception("Echec du tour %s", turn)
            await self.send_error("turn_failed", turn)
        finally:
            if not producer.done():
                producer.cancel()
            for task in pending:
                task.cancel()
            for task in [producer, *pending]:
                with contextlib.suppress(asyncio.CancelledError, Exception):
                    await task
            if not completed and self.history:
                if self.history[-1].get("role") == "user":
                    self.history.pop()
            if source == "voice" and not self._closed:
                await self.finish_voice_turn()
            else:
                self._processing = False
                if not self._closed:
                    if self._audio_active and get_settings().stt.wake_enabled:
                        self.close_session()
                        self.reset_wake()
                        await self.set_state("listening")
                        self.schedule_sleep(WAKE_IDLE_SECONDS)
                    else:
                        await self.set_state("idle")

    async def finish_voice_turn(self) -> None:
        self._processing = False
        self.cancel_command()
        self.reset_endpointer()
        settings = get_settings()
        if self._audio_active and settings.stt.wake_enabled:
            self.close_session()
            self.reset_wake()
            self._wake_cue_turn = 0
            await self.set_state("listening")
            self.schedule_sleep(WAKE_IDLE_SECONDS)
            return
        if self._audio_active and settings.conversation.continuous:
            await self.set_state("listening")
            return
        self._audio_active = False
        self.cancel_sleep()
        self.close_session()
        await self.set_state("idle")

    async def produce(
        self,
        messages: list[dict[str, str]],
        filter_: ReasoningFilter,
        chunker: SentenceChunker,
        queue: asyncio.Queue[str | None],
        turn: int,
        parts: list[str],
        metrics: dict[str, float | None],
    ) -> None:
        try:
            async for delta in get_llm().stream(messages):
                clean = filter_.feed(delta)
                if not clean:
                    continue
                if metrics["first_token"] is None:
                    metrics["first_token"] = time.perf_counter()
                parts.append(clean)
                await self.send_json(
                    {"type": "assistant_delta", "turn_id": turn, "text": clean}
                )
                for sentence in chunker.feed(clean):
                    await queue.put(sentence)
            tail = filter_.flush()
            if tail:
                if metrics["first_token"] is None:
                    metrics["first_token"] = time.perf_counter()
                parts.append(tail)
                await self.send_json(
                    {"type": "assistant_delta", "turn_id": turn, "text": tail}
                )
                for sentence in chunker.feed(tail):
                    await queue.put(sentence)
            last = chunker.flush()
            if last:
                await queue.put(last)
        except asyncio.CancelledError:
            raise
        except LLMError as error:
            await self.send_error(error.code, turn)
        except Exception:
            logger.exception("Echec du flux Gemma")
            await self.send_error("llm_failed", turn)
        finally:
            await queue.put(None)

    async def synthesize(self, sentence: str, turn: int):
        settings = get_settings()
        try:
            return await get_registry().synthesize(
                sentence,
                engine_id=settings.tts.engine or None,
                voice_id=settings.tts.voice or None,
                speed=settings.tts.speed,
            )
        except VoiceUnavailable as error:
            if not self._tts_error_sent:
                self._tts_error_sent = True
                await self.send_error(error.code, turn)
        except asyncio.CancelledError:
            raise
        except Exception:
            logger.exception("Echec de synthese")
            if not self._tts_error_sent:
                self._tts_error_sent = True
                await self.send_error("tts_failed", turn)
        return None

    async def emit_audio(
        self,
        turn: int,
        task: asyncio.Task,
        metrics: dict[str, float | None],
    ) -> None:
        clip = await task
        if clip is None:
            return
        if metrics["first_audio"] is None:
            metrics["first_audio"] = time.perf_counter()
        if not self._audio_begun:
            self._audio_begun = True
            await self.send_json(
                {
                    "type": "audio_begin",
                    "turn_id": turn,
                    "sample_rate": OUTPUT_RATE,
                }
            )
            await self.set_state("speaking", turn)
        pcm = resample_pcm16(clip.pcm, clip.sample_rate, OUTPUT_RATE)
        self._seq = (self._seq + 1) & 0xFFFFFFFF
        await self.send_bytes(AUDIO_HEADER.pack(AUDIO_TYPE, self._seq) + pcm)

    async def send_metrics(
        self,
        turn: int,
        started: float,
        metrics: dict[str, float | None],
        stt_ms: float,
    ) -> None:
        payload: dict[str, Any] = {
            "type": "metrics",
            "turn_id": turn,
            "total_ms": round((time.perf_counter() - started) * 1000.0),
        }
        if metrics["first_token"] is not None:
            payload["llm_first_token_ms"] = round(
                (metrics["first_token"] - started) * 1000.0
            )
        if metrics["first_audio"] is not None:
            payload["tts_first_audio_ms"] = round(
                (metrics["first_audio"] - started) * 1000.0
            )
        if stt_ms:
            payload["stt_final_ms"] = round(stt_ms)
        await self.send_json(payload)

    # Sorties -------------------------------------------------------------

    async def send_json(self, payload: dict[str, Any]) -> None:
        if self._closed:
            return
        raw = json.dumps(payload, ensure_ascii=False)
        async with self._send_lock:
            try:
                await self.ws.send_text(raw)
            except (WebSocketDisconnect, RuntimeError):
                self._closed = True

    async def send_bytes(self, payload: bytes) -> None:
        if self._closed:
            return
        async with self._send_lock:
            try:
                await self.ws.send_bytes(payload)
            except (WebSocketDisconnect, RuntimeError):
                self._closed = True

    async def send_error(self, code: str, turn: int | None = None) -> None:
        payload: dict[str, Any] = {"type": "error", "code": code}
        if turn is not None:
            payload["turn_id"] = turn
        await self.send_json(payload)

    async def set_state(self, state: str, turn: int | None = None) -> None:
        if state == self._state and turn == self._state_turn:
            return
        self._state = state
        self._state_turn = turn
        payload: dict[str, Any] = {"type": "state", "state": state}
        if turn is not None:
            payload["turn_id"] = turn
        await self.send_json(payload)

    # Cycle de vie --------------------------------------------------------

    def busy(self) -> bool:
        return self._current is not None and not self._current.done()

    async def cancel_current(self) -> None:
        task = self._current
        self._current = None
        if task is not None and not task.done():
            task.cancel()
            with contextlib.suppress(asyncio.CancelledError):
                await task

    def reset_endpointer(self) -> None:
        self._endpointer = Endpointer(
            sensitivity=get_settings().stt.vad_sensitivity
        )

    async def cleanup(self) -> None:
        self._closed = True
        self.cancel_sleep()
        self.cancel_command()
        if self._wake is not None:
            self._wake.close()
            self._wake = None
        await self.cancel_current()
        if self._stt_ready is not None and not self._stt_ready.done():
            self._stt_ready.cancel()
            with contextlib.suppress(asyncio.CancelledError, Exception):
                await self._stt_ready
        await self.reset_stt()

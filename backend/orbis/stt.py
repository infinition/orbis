"""Client du helper Swift SpeechAnalyzer."""

from __future__ import annotations

import asyncio
import json
import struct
from collections.abc import Awaitable, Callable

from .config import LOG_DIR, get_settings, speech_helper_path

FRAME_PCM = 1
FRAME_CONTROL = 2
FRAME_STOP = 3


class SpeechError(RuntimeError):
    def __init__(self, code: str) -> None:
        super().__init__(code)
        self.code = code


class SpeechClient:
    def __init__(
        self,
        locale: str | None = None,
        on_partial: Callable[[str], Awaitable[None]] | None = None,
    ) -> None:
        settings = get_settings()
        self.locale = locale or settings.stt.locale
        self.on_partial = on_partial
        self._process: asyncio.subprocess.Process | None = None
        self._reader: asyncio.Task | None = None
        self._stderr: asyncio.Task | None = None
        self._ready: asyncio.Future[dict] | None = None
        self._final: asyncio.Future[str] | None = None
        self._write_lock = asyncio.Lock()
        self._start_error: str | None = None

    async def start(self, timeout: float = 120.0) -> dict:
        if self._process is not None and self._process.returncode is None:
            return {"locale": self.locale}
        helper = speech_helper_path()
        if not helper.exists():
            raise SpeechError("speech_helper_missing")

        self._start_error = None
        self._ready = asyncio.get_running_loop().create_future()
        try:
            self._process = await asyncio.create_subprocess_exec(
                str(helper),
                "--locale",
                self.locale,
                stdin=asyncio.subprocess.PIPE,
                stdout=asyncio.subprocess.PIPE,
                stderr=asyncio.subprocess.PIPE,
            )
        except OSError as error:
            raise SpeechError("speech_helper_failed") from error

        self._reader = asyncio.create_task(self._read_loop())
        self._stderr = asyncio.create_task(self._drain_stderr())
        try:
            info = await asyncio.wait_for(self._ready, timeout=timeout)
        except asyncio.TimeoutError as error:
            await self.close()
            raise SpeechError("speech_start_timeout") from error
        except SpeechError:
            await self.close()
            raise
        return info

    async def _drain_stderr(self) -> None:
        process = self._process
        if process is None or process.stderr is None:
            return
        LOG_DIR.mkdir(parents=True, exist_ok=True)
        with (LOG_DIR / "speech-helper.log").open("a", encoding="utf-8") as handle:
            while True:
                line = await process.stderr.readline()
                if not line:
                    break
                handle.write(line.decode("utf-8", "replace"))
                handle.flush()

    def _fail(self, code: str) -> None:
        if self._ready is not None and not self._ready.done():
            self._ready.set_exception(SpeechError(code))
        if self._final is not None and not self._final.done():
            self._final.set_exception(SpeechError(code))

    async def _read_loop(self) -> None:
        process = self._process
        if process is None or process.stdout is None:
            return
        try:
            while True:
                line = await process.stdout.readline()
                if not line:
                    break
                try:
                    event = json.loads(line)
                except json.JSONDecodeError:
                    continue
                kind = event.get("type")
                if kind == "ready":
                    if self._ready is not None and not self._ready.done():
                        self._ready.set_result(event)
                elif kind == "partial":
                    if self.on_partial is not None:
                        text = str(event.get("text") or "")
                        if text:
                            asyncio.create_task(self.on_partial(text))
                elif kind == "final":
                    if self._final is not None and not self._final.done():
                        self._final.set_result(str(event.get("text") or ""))
                elif kind == "error":
                    code = str(event.get("code") or "speech_error")
                    self._start_error = code
                    self._fail(code)
        finally:
            self._fail(self._start_error or "speech_exited")

    async def _write(self, kind: int, payload: bytes) -> None:
        process = self._process
        if process is None or process.stdin is None or process.returncode is not None:
            raise SpeechError("speech_not_running")
        async with self._write_lock:
            try:
                process.stdin.write(struct.pack(">I", len(payload)) + bytes([kind]) + payload)
                await process.stdin.drain()
            except (BrokenPipeError, ConnectionResetError) as error:
                raise SpeechError("speech_pipe_closed") from error

    async def _control(self, payload: dict) -> None:
        await self._write(FRAME_CONTROL, json.dumps(payload).encode("utf-8"))

    async def begin(self, turn_id: int) -> None:
        await self._control({"type": "begin_turn", "turn_id": turn_id})

    async def feed(self, pcm: bytes) -> None:
        await self._write(FRAME_PCM, pcm)

    async def commit(self, turn_id: int, timeout: float = 60.0) -> str:
        self._final = asyncio.get_running_loop().create_future()
        try:
            await self._control({"type": "commit", "turn_id": turn_id})
            return await asyncio.wait_for(self._final, timeout=timeout)
        except asyncio.TimeoutError as error:
            raise SpeechError("speech_timeout") from error
        finally:
            self._final = None

    async def cancel(self, turn_id: int) -> None:
        if self._final is not None and not self._final.done():
            self._final.cancel()
        self._final = None
        try:
            await self._control({"type": "cancel", "turn_id": turn_id})
        except SpeechError:
            pass

    async def close(self) -> None:
        process = self._process
        self._process = None
        if process is not None and process.returncode is None:
            if process.stdin is not None:
                try:
                    process.stdin.write(
                        struct.pack(">I", 0) + bytes([FRAME_STOP]) + b""
                    )
                    await process.stdin.drain()
                except (BrokenPipeError, ConnectionResetError):
                    pass
            try:
                await asyncio.wait_for(process.wait(), timeout=5)
            except asyncio.TimeoutError:
                process.terminate()
                try:
                    await asyncio.wait_for(process.wait(), timeout=3)
                except asyncio.TimeoutError:
                    process.kill()
                    await process.wait()
        for task in (self._reader, self._stderr):
            if task is not None and not task.done():
                task.cancel()
                try:
                    await task
                except (asyncio.CancelledError, Exception):
                    pass
        self._reader = None
        self._stderr = None

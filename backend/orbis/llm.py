"""Client Gemma local et supervision de mlx_lm.server."""

from __future__ import annotations

import asyncio
import json
import sys
from collections.abc import AsyncIterator
from pathlib import Path
from typing import Any

import httpx

from .config import LOG_DIR, Settings, get_settings, llm_base_url


class LLMError(RuntimeError):
    def __init__(self, code: str) -> None:
        super().__init__(code)
        self.code = code


class MLXServerManager:
    def __init__(self) -> None:
        self._process: asyncio.subprocess.Process | None = None
        self._lock = asyncio.Lock()

    async def _probe(self, timeout: float = 1.5) -> bool:
        try:
            async with httpx.AsyncClient(timeout=timeout) as client:
                response = await client.get(f"{llm_base_url()}/models")
                return response.status_code == 200
        except (httpx.HTTPError, OSError):
            return False

    async def status(self) -> str:
        settings = get_settings().llm
        if settings.provider == "deepseek":
            return "ready" if settings.deepseek_api_key else "missing_key"
        if await self._probe():
            return "ready"
        if self._process is not None and self._process.returncode is None:
            return "loading"
        return "offline"

    def _binary(self) -> Path:
        return Path(sys.executable).parent / "mlx_lm.server"

    async def ensure(self, timeout: float = 300.0) -> None:
        if get_settings().llm.base_url:
            if not await self._probe():
                raise LLMError("llm_unreachable")
            return
        if await self._probe():
            return

        async with self._lock:
            if await self._probe():
                return
            if self._process is None or self._process.returncode is not None:
                settings = get_settings().llm
                binary = self._binary()
                if not binary.exists():
                    raise LLMError("mlx_missing")
                LOG_DIR.mkdir(parents=True, exist_ok=True)
                log_path = LOG_DIR / "mlx-server.log"
                handle = log_path.open("a", encoding="utf-8")
                self._process = await asyncio.create_subprocess_exec(
                    str(binary),
                    "--model",
                    settings.model,
                    "--host",
                    "127.0.0.1",
                    "--port",
                    str(settings.port),
                    stdout=handle,
                    stderr=asyncio.subprocess.STDOUT,
                    start_new_session=True,
                )

        deadline = asyncio.get_running_loop().time() + timeout
        while asyncio.get_running_loop().time() < deadline:
            if await self._probe(timeout=2.0):
                return
            process = self._process
            if process is not None and process.returncode is not None:
                raise LLMError("llm_start_failed")
            await asyncio.sleep(1.0)
        raise LLMError("llm_timeout")

    async def shutdown(self) -> None:
        process = self._process
        self._process = None
        if process is None or process.returncode is not None:
            return
        try:
            process.terminate()
            await asyncio.wait_for(process.wait(), timeout=10)
        except (ProcessLookupError, asyncio.TimeoutError):
            process.kill()
            await process.wait()


class GemmaClient:
    def __init__(self, manager: MLXServerManager) -> None:
        self.manager = manager

    def _payload(
        self,
        messages: list[dict[str, str]],
        settings: Settings,
    ) -> dict[str, Any]:
        return {
            "model": settings.llm.model,
            "messages": messages,
            "stream": True,
            "max_tokens": settings.llm.max_tokens,
            "temperature": settings.llm.temperature,
            "top_p": 0.95,
            "chat_template_kwargs": {"enable_thinking": settings.llm.thinking},
        }

    async def _stream_sse(self, response: httpx.Response) -> AsyncIterator[str]:
        async for line in response.aiter_lines():
            if not line or not line.startswith("data:"):
                continue
            data = line[5:].strip()
            if not data:
                continue
            if data == "[DONE]":
                return
            try:
                event = json.loads(data)
            except json.JSONDecodeError:
                continue
            choices = event.get("choices") or []
            if not choices:
                continue
            delta = choices[0].get("delta") or {}
            content = delta.get("content")
            if content:
                yield content

    async def _stream_deepseek(
        self,
        messages: list[dict[str, str]],
        settings: Settings,
    ) -> AsyncIterator[str]:
        key = settings.llm.deepseek_api_key.strip()
        if not key:
            raise LLMError("llm_key_missing")
        base = settings.llm.deepseek_base_url.rstrip("/")
        url = f"{base}/chat/completions"
        payload = {
            "model": settings.llm.deepseek_model,
            "messages": messages,
            "stream": True,
            "max_tokens": settings.llm.max_tokens,
            "temperature": settings.llm.temperature,
            "top_p": 0.95,
        }
        headers = {
            "Authorization": f"Bearer {key}",
            "Accept": "text/event-stream",
        }
        timeout = httpx.Timeout(connect=10.0, read=180.0, write=30.0, pool=10.0)
        try:
            async with httpx.AsyncClient(timeout=timeout) as client:
                async with client.stream(
                    "POST", url, headers=headers, json=payload
                ) as response:
                    if response.status_code in {401, 403}:
                        await response.aread()
                        raise LLMError("llm_key_invalid")
                    if response.status_code == 402:
                        await response.aread()
                        raise LLMError("llm_credit")
                    if response.status_code == 429:
                        await response.aread()
                        raise LLMError("llm_busy")
                    if response.status_code != 200:
                        await response.aread()
                        raise LLMError(f"llm_http_{response.status_code}")
                    async for content in self._stream_sse(response):
                        yield content
        except httpx.HTTPError as error:
            raise LLMError("deepseek_unreachable") from error

    async def stream(self, messages: list[dict[str, str]]) -> AsyncIterator[str]:
        settings = get_settings()
        if settings.llm.provider == "deepseek":
            async for content in self._stream_deepseek(messages, settings):
                yield content
            return
        await self.manager.ensure()
        url = f"{llm_base_url()}/chat/completions"
        payload = self._payload(messages, settings)
        timeout = httpx.Timeout(connect=10.0, read=180.0, write=30.0, pool=10.0)

        async with httpx.AsyncClient(timeout=timeout) as client:
            for attempt in range(2):
                async with client.stream("POST", url, json=payload) as response:
                    if response.status_code == 400 and attempt == 0:
                        body = (await response.aread()).decode("utf-8", "replace")
                        if "chat_template" in body:
                            payload.pop("chat_template_kwargs", None)
                            continue
                    if response.status_code != 200:
                        await response.aread()
                        raise LLMError(f"llm_http_{response.status_code}")
                    async for content in self._stream_sse(response):
                        yield content
                    return
        raise LLMError("llm_stream_failed")


_manager = MLXServerManager()
_client = GemmaClient(_manager)


def get_llm() -> GemmaClient:
    return _client


def get_manager() -> MLXServerManager:
    return _manager

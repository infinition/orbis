"""Serveur local d'Orbis."""

from __future__ import annotations

import json
import logging
from contextlib import asynccontextmanager
from typing import Any
from urllib.parse import quote

from fastapi import FastAPI, Query, Request, WebSocket
from fastapi.responses import FileResponse, JSONResponse, Response
from fastapi.staticfiles import StaticFiles
from pydantic import BaseModel, Field
from starlette.middleware.base import BaseHTTPMiddleware

from . import __version__
from .audio import pcm16_wav_bytes
from .config import (
    WEB_DIR,
    get_settings,
    save_settings,
    speech_helper_path,
    update_settings,
)
from .llm import get_manager
from .tts.registry import VoiceUnavailable, get_registry
from .ws import ConversationSession

logger = logging.getLogger("orbis")
logger.setLevel(logging.INFO)
if not logger.handlers:
    handler = logging.StreamHandler()
    handler.setFormatter(logging.Formatter("%(levelname)s %(name)s: %(message)s"))
    logger.addHandler(handler)


@asynccontextmanager
async def lifespan(_: FastAPI):
    yield
    await get_registry().close()
    await get_manager().shutdown()


app = FastAPI(
    title="Orbis",
    version=__version__,
    docs_url=None,
    redoc_url=None,
    lifespan=lifespan,
)

CSP_BASE = (
    "default-src 'self'; "
    "script-src 'self'; "
    "style-src 'self'; "
    "img-src 'self' data: blob:; "
    "font-src 'self'; "
    "media-src 'self' blob:; "
    "object-src 'none'; "
    "frame-ancestors 'none'; "
    "base-uri 'none'; "
    "form-action 'self'"
)


class SecurityHeaders(BaseHTTPMiddleware):
    async def dispatch(self, request: Request, call_next):
        response = await call_next(request)
        host = request.headers.get("host", "127.0.0.1:8765")
        scheme = request.url.scheme
        ws_scheme = "wss" if scheme == "https" else "ws"
        response.headers["Content-Security-Policy"] = (
            f"{CSP_BASE}; connect-src 'self' {ws_scheme}://{host}"
        )
        response.headers["Referrer-Policy"] = "strict-origin-when-cross-origin"
        response.headers["X-Content-Type-Options"] = "nosniff"
        response.headers["X-Frame-Options"] = "DENY"
        response.headers["Permissions-Policy"] = "microphone=(self), camera=(), geolocation=()"
        response.headers["Cross-Origin-Opener-Policy"] = "same-origin"
        response.headers["Cache-Control"] = "no-store" if request.url.path.startswith(
            "/api/"
        ) else response.headers.get("Cache-Control", "no-cache")
        return response


app.add_middleware(SecurityHeaders)


@app.get("/api/health")
async def health() -> dict[str, Any]:
    settings = get_settings()
    registry = get_registry()
    voices = await registry.voices()
    return {
        "status": "ok",
        "version": __version__,
        "language": settings.conversation.language,
        "components": {
            "server": "ready",
            "llm": await get_manager().status(),
            "tts": "ready" if voices else "unavailable",
            "stt": "ready" if speech_helper_path().exists() else "missing",
        },
    }


def public_settings() -> dict[str, Any]:
    data = get_settings().model_dump()
    llm = data.get("llm", {})
    llm["deepseek_api_key_set"] = bool(llm.get("deepseek_api_key"))
    llm["deepseek_api_key"] = ""
    return data


@app.get("/api/settings")
async def read_settings() -> dict[str, Any]:
    return public_settings()


@app.put("/api/settings")
async def write_settings(payload: dict[str, Any]) -> dict[str, Any]:
    llm = payload.get("llm")
    if isinstance(llm, dict):
        llm.pop("deepseek_api_key_set", None)
        key = llm.get("deepseek_api_key")
        if key is None or (isinstance(key, str) and not key.strip()):
            llm.pop("deepseek_api_key", None)
        elif isinstance(key, str):
            llm["deepseek_api_key"] = key.strip()
    update_settings(payload)
    return public_settings()


@app.delete("/api/settings/llm-key")
async def delete_llm_key() -> dict[str, Any]:
    settings = get_settings().model_copy(deep=True)
    settings.llm.deepseek_api_key = ""
    save_settings(settings)
    return public_settings()


class PreviewRequest(BaseModel):
    text: str = Field(min_length=1, max_length=600)
    engine: str | None = None
    voice: str | None = None
    speed: float = Field(default=1.0, ge=0.6, le=1.6)


@app.get("/api/tts/engines")
async def tts_engines() -> dict[str, Any]:
    registry = get_registry()
    return {"engines": await registry.engine_statuses()}


@app.get("/api/tts/voices")
async def tts_voices(refresh: bool = Query(default=False)) -> dict[str, Any]:
    registry = get_registry()
    voices = [voice.as_dict() for voice in await registry.voices(refresh=refresh)]
    try:
        engine, voice = await registry.default_selection()
        default = {"engine": engine.id, "voice": voice}
    except VoiceUnavailable:
        default = {"engine": None, "voice": None}
    return {"voices": voices, "default": default}


@app.post("/api/tts/preview")
async def tts_preview(payload: PreviewRequest) -> Response:
    text = payload.text.strip()
    if not text:
        return JSONResponse({"error": "empty_text"}, status_code=422)
    registry = get_registry()
    try:
        clip = await registry.synthesize(
            text,
            engine_id=payload.engine,
            voice_id=payload.voice,
            speed=payload.speed,
        )
    except VoiceUnavailable as error:
        return JSONResponse({"error": error.code}, status_code=503)
    wav = pcm16_wav_bytes(clip.pcm, clip.sample_rate)
    return Response(
        content=wav,
        media_type="audio/wav",
        headers={
            "Cache-Control": "no-store",
            "X-Orbis-Synthesis-Ms": f"{clip.latency_ms:.0f}",
            "X-Orbis-Audio-Ms": f"{clip.duration_ms:.0f}",
            "X-Orbis-Sample-Rate": str(clip.sample_rate),
            "X-Orbis-Engine": clip.engine,
            "X-Orbis-Voice": quote(clip.voice, safe=""),
        },
    )


@app.get("/manifest.webmanifest")
async def manifest(lang: str = Query(default="fr")) -> Response:
    language = lang if lang in {"fr", "en"} else "fr"
    description = "Assistant vocal local"
    try:
        catalog = json.loads(
            (WEB_DIR / "locales" / f"{language}.json").read_text(encoding="utf-8")
        )
        description = catalog.get("app", {}).get("description", description)
    except (OSError, json.JSONDecodeError):
        pass
    payload = {
        "name": "Orbis",
        "short_name": "Orbis",
        "description": description,
        "lang": language,
        "dir": "ltr",
        "start_url": "/",
        "scope": "/",
        "display": "standalone",
        "orientation": "any",
        "background_color": "#121213",
        "theme_color": "#121213",
        "icons": [
            {
                "src": "/static/icons/icon-192.png",
                "sizes": "192x192",
                "type": "image/png",
                "purpose": "any",
            },
            {
                "src": "/static/icons/icon-512.png",
                "sizes": "512x512",
                "type": "image/png",
                "purpose": "any",
            },
            {
                "src": "/static/icons/icon-maskable-512.png",
                "sizes": "512x512",
                "type": "image/png",
                "purpose": "maskable",
            },
            {
                "src": "/static/icons/icon.svg",
                "sizes": "any",
                "type": "image/svg+xml",
            },
        ],
    }
    return JSONResponse(
        payload,
        media_type="application/manifest+json",
        headers={"Cache-Control": "no-cache"},
    )


@app.websocket("/ws")
async def websocket_endpoint(websocket: WebSocket) -> None:
    await websocket.accept()
    session = ConversationSession(websocket)
    await session.run()


@app.get("/")
async def index() -> Response:
    return FileResponse(WEB_DIR / "index.html", media_type="text/html")


app.mount("/static", StaticFiles(directory=WEB_DIR), name="static")

"""Serveur local d'Orbis."""

from __future__ import annotations

import json
from typing import Any

from fastapi import FastAPI, Query, Request
from fastapi.responses import FileResponse, JSONResponse, Response
from fastapi.staticfiles import StaticFiles
from starlette.middleware.base import BaseHTTPMiddleware

from . import __version__
from .config import WEB_DIR, get_settings, update_settings

app = FastAPI(title="Orbis", version=__version__, docs_url=None, redoc_url=None)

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
    return {
        "status": "ok",
        "version": __version__,
        "language": settings.conversation.language,
        "components": {
            "server": "ready",
        },
    }


@app.get("/api/settings")
async def read_settings() -> dict[str, Any]:
    return get_settings().model_dump()


@app.put("/api/settings")
async def write_settings(payload: dict[str, Any]) -> dict[str, Any]:
    settings = update_settings(payload)
    return settings.model_dump()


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


@app.get("/")
async def index() -> Response:
    return FileResponse(WEB_DIR / "index.html", media_type="text/html")


app.mount("/static", StaticFiles(directory=WEB_DIR), name="static")

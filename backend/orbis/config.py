"""Configuration et chemins du projet."""

from __future__ import annotations

import json
import os
import threading
from pathlib import Path
from typing import Literal

from pydantic import BaseModel, Field

PROJECT_ROOT = Path(__file__).resolve().parents[2]
WEB_DIR = PROJECT_ROOT / "web"
DATA_DIR = PROJECT_ROOT / "data"
PROMPTS_DIR = Path(__file__).resolve().parent / "prompts"
LOG_DIR = DATA_DIR / "logs"
TMP_DIR = DATA_DIR / "tmp"
PIPER_DIR = DATA_DIR / "voices" / "piper"
KOKORO_DIR = DATA_DIR / "voices" / "kokoro"
WAKE_MODEL_DIR = Path(__file__).resolve().parent / "models" / "wake"
WAKE_PHRASE = "Orbis, réveille-toi"
SUPERTONIC_DIR = Path(
    os.environ.get("ORBIS_SUPERTONIC_DIR", Path.home() / ".cache" / "supertonic3")
).expanduser()
SETTINGS_PATH = DATA_DIR / "settings.json"

for directory in (DATA_DIR, LOG_DIR, TMP_DIR, PIPER_DIR, KOKORO_DIR):
    directory.mkdir(parents=True, exist_ok=True)


class STTSettings(BaseModel):
    locale: str = "fr-FR"
    vad_sensitivity: float = Field(default=0.5, ge=0.0, le=1.0)
    wake_enabled: bool = False
    wake_word: str = Field(default=WAKE_PHRASE, max_length=80)


class LLMSettings(BaseModel):
    provider: Literal["local", "deepseek"] = "local"
    model: str = "mlx-community/gemma-4-e4b-it-4bit"
    base_url: str | None = None
    port: int = Field(default=8080, ge=1024, le=65535)
    temperature: float = Field(default=0.6, ge=0.0, le=2.0)
    max_tokens: int = Field(default=320, ge=32, le=2048)
    thinking: bool = False
    # Identifiant officiel de DeepSeek V4 Flash, l'alias deepseek-v4-flash reste accepté.
    deepseek_model: str = "deepseek-flash"
    deepseek_base_url: str = "https://api.deepseek.com"
    deepseek_api_key: str = ""


class TTSSettings(BaseModel):
    engine: str = "apple"
    voice: str = ""
    speed: float = Field(default=1.0, ge=0.7, le=1.4)


class ConversationSettings(BaseModel):
    language: Literal["fr", "en"] = "fr"
    auto_speak: bool = True
    barge_in: bool = True
    continuous: bool = True


class Settings(BaseModel):
    stt: STTSettings = Field(default_factory=STTSettings)
    llm: LLMSettings = Field(default_factory=LLMSettings)
    tts: TTSSettings = Field(default_factory=TTSSettings)
    conversation: ConversationSettings = Field(default_factory=ConversationSettings)


_lock = threading.Lock()
_settings: Settings | None = None


def _env_float(name: str, current: float) -> float:
    raw = os.environ.get(name)
    if raw is None or raw == "":
        return current
    try:
        return float(raw)
    except ValueError:
        return current


def _env_int(name: str, current: int) -> int:
    raw = os.environ.get(name)
    if raw is None or raw == "":
        return current
    try:
        return int(raw)
    except ValueError:
        return current


def _apply_env(settings: Settings) -> Settings:
    settings.conversation.language = os.environ.get(
        "ORBIS_LANGUAGE", settings.conversation.language
    )
    settings.stt.locale = os.environ.get("ORBIS_STT_LOCALE", settings.stt.locale)
    settings.stt.vad_sensitivity = _env_float(
        "ORBIS_VAD_SENSITIVITY", settings.stt.vad_sensitivity
    )
    settings.llm.provider = os.environ.get(
        "ORBIS_LLM_PROVIDER", settings.llm.provider
    )
    settings.llm.model = os.environ.get("ORBIS_LLM_MODEL", settings.llm.model)
    settings.llm.base_url = os.environ.get("ORBIS_LLM_BASE_URL", settings.llm.base_url)
    settings.llm.port = _env_int("ORBIS_LLM_PORT", settings.llm.port)
    settings.llm.thinking = os.environ.get("ORBIS_LLM_THINKING", "").lower() in {
        "1",
        "true",
        "yes",
    }
    settings.llm.deepseek_model = os.environ.get(
        "ORBIS_DEEPSEEK_MODEL", settings.llm.deepseek_model
    )
    settings.llm.deepseek_base_url = os.environ.get(
        "ORBIS_DEEPSEEK_BASE_URL", settings.llm.deepseek_base_url
    )
    settings.llm.deepseek_api_key = os.environ.get(
        "ORBIS_DEEPSEEK_API_KEY", settings.llm.deepseek_api_key
    )
    settings.tts.engine = os.environ.get("ORBIS_TTS_ENGINE", settings.tts.engine)
    settings.tts.voice = os.environ.get("ORBIS_TTS_VOICE", settings.tts.voice)
    return settings


def load_settings() -> Settings:
    global _settings
    with _lock:
        if _settings is not None:
            return _settings
        data: dict = {}
        if SETTINGS_PATH.exists():
            try:
                data = json.loads(SETTINGS_PATH.read_text(encoding="utf-8"))
            except (OSError, json.JSONDecodeError):
                data = {}
        settings = Settings.model_validate(data)
        settings.stt.wake_word = WAKE_PHRASE
        _settings = _apply_env(settings)
        return _settings


def get_settings() -> Settings:
    return load_settings()


def save_settings(settings: Settings) -> None:
    global _settings
    with _lock:
        _settings = settings
        SETTINGS_PATH.write_text(
            settings.model_dump_json(indent=2) + "\n", encoding="utf-8"
        )
        try:
            SETTINGS_PATH.chmod(0o600)
        except OSError:
            pass


def update_settings(patch: dict) -> Settings:
    current = load_settings()
    merged = current.model_copy(deep=True)
    for section, values in patch.items():
        if not hasattr(merged, section) or not isinstance(values, dict):
            continue
        target = getattr(merged, section)
        for key, value in values.items():
            if hasattr(target, key):
                setattr(target, key, value)
    validated = Settings.model_validate(merged.model_dump())
    validated.stt.wake_word = WAKE_PHRASE
    save_settings(validated)
    return validated


def load_prompt(language: str) -> str:
    path = PROMPTS_DIR / f"{language}.txt"
    if not path.exists():
        path = PROMPTS_DIR / "fr.txt"
    return path.read_text(encoding="utf-8").strip()


def llm_base_url() -> str:
    settings = get_settings()
    if settings.llm.base_url:
        return settings.llm.base_url.rstrip("/")
    return f"http://127.0.0.1:{settings.llm.port}/v1"


def speech_helper_path() -> Path:
    override = os.environ.get("ORBIS_SPEECH_HELPER")
    if override:
        return Path(override).expanduser()
    installed = (
        Path.home()
        / "Library/Application Support/Orbis/bin/OrbisSpeech.app/Contents/MacOS/orbis-speech"
    )
    if installed.exists():
        return installed
    return PROJECT_ROOT / "native/.build/OrbisSpeech.app/Contents/MacOS/orbis-speech"

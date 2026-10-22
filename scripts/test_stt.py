"""Teste le helper SpeechAnalyzer avec un WAV, sans micro."""

from __future__ import annotations

import argparse
import asyncio
import json
import os
import struct
import subprocess
import sys
from pathlib import Path

import numpy as np
import soundfile as sf

ROOT = Path(__file__).resolve().parents[1]
DEFAULT_HELPER = (
    Path.home()
    / "Library/Application Support/Orbis/bin/OrbisSpeech.app/Contents/MacOS/orbis-speech"
)
FRAME_SAMPLES = 320


def helper_path() -> Path:
    override = os.environ.get("ORBIS_SPEECH_HELPER")
    if override:
        return Path(override).expanduser()
    return DEFAULT_HELPER


def make_wav(path: Path, text: str, voice: str = "Thomas") -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run(
        [
            "say",
            "-v",
            voice,
            "-o",
            str(path),
            "--file-format=WAVE",
            "--data-format=LEI16@16000",
            text,
        ],
        check=True,
    )


def frame_bytes(data: bytes) -> bytes:
    return struct.pack(">I", len(data)) + bytes([1]) + data


def control_bytes(payload: dict) -> bytes:
    data = json.dumps(payload).encode("utf-8")
    return struct.pack(">I", len(data)) + bytes([2]) + data


async def run(wav_path: Path, expected: str, locale: str) -> int:
    helper = helper_path()
    if not helper.exists():
        print(f"helper introuvable: {helper}", file=sys.stderr)
        return 2

    samples, rate = sf.read(wav_path, dtype="int16", always_2d=False)
    if samples.ndim > 1:
        samples = samples.mean(axis=1).astype(np.int16)
    if rate != 16000:
        print(f"fréquence inattendue: {rate}", file=sys.stderr)
        return 2

    process = await asyncio.create_subprocess_exec(
        str(helper),
        "--locale",
        locale,
        stdin=asyncio.subprocess.PIPE,
        stdout=asyncio.subprocess.PIPE,
        stderr=asyncio.subprocess.PIPE,
    )
    assert process.stdin and process.stdout and process.stderr

    events: list[dict] = []
    partials: list[str] = []
    error_code = ""

    async def read_events() -> None:
        nonlocal error_code
        while True:
            line = await process.stdout.readline()
            if not line:
                break
            try:
                event = json.loads(line)
            except json.JSONDecodeError:
                continue
            events.append(event)
            if event.get("type") == "partial":
                partials.append(event.get("text", ""))
                print(f"partiel: {event.get('text', '')}")
            elif event.get("type") == "error":
                error_code = event.get("code", "unknown")
                print(f"erreur: {event}", file=sys.stderr)

    reader = asyncio.create_task(read_events())

    async def wait_for(event_type: str, timeout: float = 60.0) -> dict | None:
        deadline = asyncio.get_running_loop().time() + timeout
        while asyncio.get_running_loop().time() < deadline:
            for event in events:
                if event.get("type") == event_type:
                    return event
                if event.get("type") == "error":
                    return event
            if process.returncode is not None:
                return None
            await asyncio.sleep(0.05)
        return None

    ready = await wait_for("ready", timeout=40)
    if not ready or ready.get("type") == "error":
        print(f"helper non prêt: {ready}", file=sys.stderr)
        process.kill()
        await process.wait()
        return 1
    print(f"prêt: {ready}")

    process.stdin.write(control_bytes({"type": "begin_turn", "turn_id": 1}))
    await process.stdin.drain()

    pcm = samples.astype("<i2").tobytes()
    for offset in range(0, len(pcm), FRAME_SAMPLES * 2):
        process.stdin.write(frame_bytes(pcm[offset : offset + FRAME_SAMPLES * 2]))
        await process.stdin.drain()
        await asyncio.sleep(0.004)

    process.stdin.write(control_bytes({"type": "commit", "turn_id": 1}))
    await process.stdin.drain()

    final = await wait_for("final", timeout=60)
    process.stdin.write(control_bytes({"type": "shutdown"}))
    await process.stdin.drain()
    try:
        await asyncio.wait_for(process.wait(), timeout=10)
    except asyncio.TimeoutError:
        process.kill()
        await process.wait()
    await reader

    stderr = (await process.stderr.read()).decode("utf-8", "replace").strip()
    if stderr:
        print(stderr, file=sys.stderr)

    if error_code:
        print(f"échec: {error_code}", file=sys.stderr)
        return 1
    if not final or final.get("type") != "final":
        print("aucun résultat final", file=sys.stderr)
        return 1

    text = final.get("text", "")
    print(f"final: {text}")

    def normalize(value: str) -> str:
        cleaned = value.lower().replace("'", "").replace("’", "")
        return " ".join(
            word.strip(".,!?;:()«»\"") for word in cleaned.split() if word.strip(".,!?;:()«»\"")
        )

    normalized = f" {normalize(text)} "
    words = normalize(expected).split()
    missing = [word for word in words if f" {word} " not in normalized]
    if not text.strip():
        print("transcription vide", file=sys.stderr)
        return 1
    if missing:
        print(f"mots manquants: {missing}", file=sys.stderr)
        return 1
    print("test STT réussi")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("wav", nargs="?")
    parser.add_argument("--locale", default="fr-FR")
    parser.add_argument("--expected", default="Bonjour, quel temps fait-il aujourd'hui ?")
    parser.add_argument("--text", default="Bonjour, quel temps fait-il aujourd'hui ?")
    parser.add_argument("--voice", default="Thomas")
    args = parser.parse_args()

    wav_path = Path(args.wav) if args.wav else ROOT / "data/tmp/ask.wav"
    if not wav_path.exists():
        print(f"génération de {wav_path}")
        make_wav(wav_path, args.text, args.voice)

    return asyncio.run(run(wav_path, args.expected, args.locale))


if __name__ == "__main__":
    raise SystemExit(main())

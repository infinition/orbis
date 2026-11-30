import numpy as np

from orbis.audio import (
    FRAME_BYTES,
    Endpointer,
    float_to_pcm16,
    pcm16_rms,
    read_wav,
    resample_pcm16,
    wav_bytes,
)

SAMPLE_RATE = 16000


def tone(frames: int, amplitude: float = 0.3) -> bytes:
    samples = amplitude * np.sin(2 * np.pi * 220 * np.arange(frames) / SAMPLE_RATE)
    return float_to_pcm16(samples.astype(np.float32))


def silence(frames: int) -> bytes:
    return b"\x00\x00" * frames


def test_rms_of_silence_and_tone() -> None:
    assert pcm16_rms(silence(FRAME_BYTES // 2)) == 0.0
    assert 0.15 < pcm16_rms(tone(320)) < 0.35


def test_endpointer_detects_speech() -> None:
    endpointer = Endpointer(sensitivity=0.8, silence_ms=200, min_speech_ms=100)
    events = []

    for _ in range(10):
        events.extend(endpointer.process(silence(320)))
    assert events == []
    assert not endpointer.speaking

    for _ in range(10):
        events.extend(endpointer.process(tone(320)))
    assert [event.kind for event in events] == ["speech_start"]
    assert endpointer.speaking

    for _ in range(15):
        events.extend(endpointer.process(silence(320)))
    assert [event.kind for event in events] == ["speech_start", "speech_end"]
    assert not endpointer.speaking


def test_short_noise_does_not_trigger() -> None:
    endpointer = Endpointer(sensitivity=0.7)
    events = []
    events.extend(endpointer.process(tone(320)))
    events.extend(endpointer.process(silence(320)))
    assert events == []


def test_short_tail_does_not_hold_the_utterance_open() -> None:
    endpointer = Endpointer(sensitivity=0.7, silence_ms=200, min_speech_ms=250)
    events = []

    for _ in range(5):
        events.extend(endpointer.process(tone(320)))
    for _ in range(15):
        events.extend(endpointer.process(silence(320)))

    assert events == []
    assert not endpointer.speaking

    for _ in range(20):
        events.extend(endpointer.process(tone(320)))
    assert [event.kind for event in events] == ["speech_start"]
    assert endpointer.speaking


def test_resample_keeps_duration() -> None:
    source = tone(SAMPLE_RATE // 2)
    converted = resample_pcm16(source, SAMPLE_RATE, 24000)
    expected = 24000 // 2 * 2
    assert abs(len(converted) - expected) <= 4


def test_wav_roundtrip() -> None:
    samples = np.sin(2 * np.pi * 440 * np.arange(1600) / SAMPLE_RATE).astype(np.float32)
    data = wav_bytes(samples, SAMPLE_RATE)
    decoded, rate = read_wav(data)
    assert rate == SAMPLE_RATE
    assert decoded.shape == samples.shape
    assert np.max(np.abs(decoded - samples)) < 0.001

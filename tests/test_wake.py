import numpy as np

from orbis.wake import WakeSpotter, model_available


def test_wake_model_files_are_installed() -> None:
    assert model_available()


def test_silence_does_not_trigger_the_detector() -> None:
    spotter = WakeSpotter()
    frame = np.zeros(320, dtype=np.int16).tobytes()
    for _ in range(120):
        assert not spotter.process(frame)
    assert 0.0 <= spotter.last_score <= 1.0


def test_detector_reports_a_probability() -> None:
    spotter = WakeSpotter()
    rng = np.random.default_rng(0)
    frame = rng.integers(-400, 400, 320, dtype=np.int16).tobytes()
    assert not spotter.process(frame)
    assert 0.0 <= spotter.last_score <= 1.0

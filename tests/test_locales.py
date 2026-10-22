import json
from pathlib import Path

LOCALES = Path(__file__).resolve().parents[1] / "web" / "locales"


def flatten(value: dict, prefix: str = "") -> dict[str, str]:
    output: dict[str, str] = {}
    for key, item in value.items():
        path = f"{prefix}.{key}" if prefix else key
        if isinstance(item, dict):
            output.update(flatten(item, path))
        else:
            output[path] = item
    return output


def load(language: str) -> dict[str, str]:
    return flatten(json.loads((LOCALES / f"{language}.json").read_text(encoding="utf-8")))


def test_locale_parity() -> None:
    french = load("fr")
    english = load("en")
    assert set(french) == set(english)


def test_locale_values_are_translated() -> None:
    french = load("fr")
    english = load("en")
    identical = {
        key
        for key, value in french.items()
        if value == english.get(key)
        and key
        not in {
            "app.title",
            "app.local",
            "app.deepseek",
            "chat.orbis",
            "settings.audio",
            "settings.conversation",
            "settings.wakePlaceholder",
            "settings.apiKeyPlaceholder",
            "settings.providerDeepseek",
        }
    }
    assert not identical, f"valeurs identiques: {sorted(identical)}"


def test_no_em_dash_in_locales() -> None:
    for path in LOCALES.glob("*.json"):
        assert "—" not in path.read_text(encoding="utf-8"), path.name

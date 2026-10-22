import json

import pytest
from fastapi.testclient import TestClient

from orbis import config
from orbis.app import app
from orbis.llm import GemmaClient, LLMError, MLXServerManager


@pytest.fixture
def settings_file(monkeypatch, tmp_path):
    settings = config.Settings()
    settings.llm.provider = "deepseek"
    settings.llm.deepseek_api_key = "sk-secret"
    path = tmp_path / "settings.json"
    monkeypatch.setattr(config, "_settings", settings)
    monkeypatch.setattr(config, "SETTINGS_PATH", path)
    return path


def test_settings_never_return_the_api_key(settings_file) -> None:
    client = TestClient(app)
    body = client.get("/api/settings").json()
    assert body["llm"]["deepseek_api_key"] == ""
    assert body["llm"]["deepseek_api_key_set"] is True
    assert "sk-secret" not in json.dumps(body)


def test_saving_settings_without_a_key_keeps_the_stored_key(
    settings_file,
) -> None:
    client = TestClient(app)
    response = client.put(
        "/api/settings", json={"llm": {"provider": "deepseek"}}
    )
    assert response.status_code == 200
    assert config.get_settings().llm.deepseek_api_key == "sk-secret"
    assert response.json()["llm"]["deepseek_api_key_set"] is True


def test_saving_a_new_key_trims_it_and_delete_clears_it(settings_file) -> None:
    client = TestClient(app)
    response = client.put(
        "/api/settings",
        json={"llm": {"provider": "deepseek", "deepseek_api_key": "  sk-new  "}},
    )
    assert response.status_code == 200
    assert config.get_settings().llm.deepseek_api_key == "sk-new"
    assert response.json()["llm"]["deepseek_api_key"] == ""

    response = client.delete("/api/settings/llm-key")
    assert response.status_code == 200
    assert config.get_settings().llm.deepseek_api_key == ""
    assert response.json()["llm"]["deepseek_api_key_set"] is False


async def test_deepseek_requires_a_key(settings_file) -> None:
    config.get_settings().llm.deepseek_api_key = ""
    client = GemmaClient(MLXServerManager())
    with pytest.raises(LLMError) as error:
        async for _ in client.stream([{"role": "user", "content": "Bonjour"}]):
            pass
    assert error.value.code == "llm_key_missing"

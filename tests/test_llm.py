import json
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from threading import Thread

import pytest

from orbis import config
from orbis.llm import GemmaClient, LLMError, MLXServerManager


@pytest.fixture
def deepseek_server(monkeypatch):
    seen: dict = {}

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args) -> None:
            pass

        def do_POST(self) -> None:
            length = int(self.headers.get("Content-Length", "0"))
            seen["payload"] = json.loads(self.rfile.read(length))
            seen["authorization"] = self.headers.get("Authorization")
            if seen["authorization"] != "Bearer sk-test":
                self.send_response(401)
                self.send_header("Content-Type", "application/json")
                self.end_headers()
                self.wfile.write(b'{"error": "invalid key"}')
                return
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.end_headers()
            for token in ("Bon", "jour"):
                event = {"choices": [{"delta": {"content": token}}]}
                self.wfile.write(f"data: {json.dumps(event)}\n\n".encode())
            self.wfile.write(b"data: [DONE]\n\n")

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    thread = Thread(target=server.serve_forever, daemon=True)
    thread.start()

    settings = config.Settings()
    settings.llm.provider = "deepseek"
    settings.llm.deepseek_api_key = "sk-test"
    settings.llm.deepseek_base_url = f"http://127.0.0.1:{server.server_port}"
    monkeypatch.setattr(config, "_settings", settings)
    yield seen
    server.shutdown()
    server.server_close()


async def test_deepseek_streams_text_and_sends_the_key(deepseek_server) -> None:
    client = GemmaClient(MLXServerManager())
    parts = [
        part
        async for part in client.stream(
            [{"role": "user", "content": "Bonjour"}]
        )
    ]
    assert "".join(parts) == "Bonjour"
    assert deepseek_server["authorization"] == "Bearer sk-test"
    payload = deepseek_server["payload"]
    assert payload["model"] == "deepseek-flash"
    assert payload["stream"] is True
    assert "chat_template_kwargs" not in payload


async def test_deepseek_reports_a_rejected_key(deepseek_server) -> None:
    config.get_settings().llm.deepseek_api_key = "sk-wrong"
    client = GemmaClient(MLXServerManager())
    with pytest.raises(LLMError) as error:
        async for _ in client.stream([{"role": "user", "content": "Bonjour"}]):
            pass
    assert error.value.code == "llm_key_invalid"

"""Loopback fixture for the system translation UI test.
Локальний тестовий сервіс для системного вікна перекладу.
"""

import argparse
import json
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


class Handler(BaseHTTPRequestHandler):
    requests = []

    def do_GET(self):
        if self.path == "/qa/status":
            body = json.dumps(self.requests).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        if self.path == "/scroll":
            sections = "".join(
                f"<section><p id='part{index}'>Bonjour section{index}.</p></section>"
                for index in range(1, 25)
            )
            body = ("<!doctype html><meta name='viewport' content='width=device-width,initial-scale=1'>"
                    "<title>Safari viewport QA</title><style>body{margin:24px;font:26px/1.5 system-ui;overflow-anchor:none}"
                    "section{height:700px}nav{position:fixed;top:0;right:20px;background:#eee;padding:10px}"
                    "button{font-size:18px}textarea{font-size:22px}</style>"
                    "<nav translate='no'><button onclick=\"document.querySelector('#part12').scrollIntoView()\">Середина</button> "
                    "<button onclick=\"scrollTo(0,0)\">Початок</button> "
                    "<button onclick=\"const p=document.createElement('p');p.textContent='Bonjour dynamique.';document.querySelector('section').prepend(p)\">Новий текст</button></nav>"
                    "<h1 translate='no'>Перевірка поступового перекладу</h1>"
                    "<textarea>Private draft</textarea>" + sections).encode()
            self.send_response(200)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        body = b"<html><meta name='viewport' content='width=device-width, initial-scale=1'><p style='font-size:28px;margin:24px'>Bonjour.</p><textarea style='font-size:28px;margin:24px'>Bonjour.</textarea></html>"
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        try:
            request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            if self.path != "/v1/chat/completions" or request["model"] != "test":
                raise ValueError("Unexpected fixture request / Неочікуваний тестовий запит")
        except (KeyError, IndexError, TypeError, ValueError):
            self.send_error(400)
            return
        source = request["messages"][-1]["content"].rsplit("\n\n", 1)[-1]
        self.requests.append(source)
        if "Good mornng" in source:
            translated = "Good morning."
        elif "Attendez" in source:
            # Leave time to exercise cancellation without contacting a provider.
            # Даємо час перевірити скасування без звернення до сервісу.
            time.sleep(3)
            translated = "Please wait."
        elif "Bonjour" in source:
            translated = source.replace("Bonjour", "Good morning")
        else:
            self.send_error(400)
            return
        event = json.dumps({"choices": [{"delta": {"content": translated}}]})
        body = f"data: {event}\n\ndata: [DONE]\n\n".encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        try:
            self.wfile.write(body)
        except (BrokenPipeError, ConnectionResetError):
            # Cancellation is expected in the dedicated UI scenario.
            # У відповідному сценарії скасування є очікуваним.
            pass


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", type=int, default=59203)
    args = parser.parse_args()
    server = ThreadingHTTPServer(("127.0.0.1", args.port), Handler)
    print(f"Test service / Тестовий сервіс: http://127.0.0.1:{server.server_port}/v1", flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()

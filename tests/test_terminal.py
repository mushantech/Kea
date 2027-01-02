"""Drive real terminal input and model discovery without personal data."""
from contextlib import contextmanager
import fcntl
import json
import os
import pty
import re
import select
import signal
import struct
import subprocess
import termios
import threading
import time
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import test_cli as cli


@contextmanager
def terminal(test, *args):
    master, slave = pty.openpty()

    def resize(w, h):
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", h, w, 0, 0))

    resize(96, 29)
    log = bytearray()
    proc = subprocess.Popen(
        [cli.CLI, *args], cwd=test.work, env=dict(test.env, TERM="xterm-256color", NO_COLOR="1"),
        stdin=slave, stdout=slave, stderr=slave, start_new_session=True)
    offset = 0

    def expect(phrase, command="", seconds=10):
        nonlocal offset
        if command:
            os.write(master, command.encode())
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            if select.select([master], [], [], .05)[0]:
                part = os.read(master, 65536)
                if not part:
                    break
                log.extend(part)
            clean = re.sub(rb"\x1b\[[?0-9;:]*[ -/]*[@-~]", b"", log[offset:])
            if phrase.replace(" ", "").encode() in clean.replace(b" ", b"") or phrase.encode() in log[offset:]:
                offset = len(log)
                return
            if proc.poll() is not None:
                break
        test.fail("Did not receive terminal output " + repr(phrase))

    def size(w, h):
        resize(w, h)
        proc.send_signal(signal.SIGWINCH)

    try:
        yield expect, size, proc, log
    finally:
        if proc.poll() is None:
            proc.kill()
        proc.wait(timeout=4)
        os.close(master)
        os.close(slave)
        test.assertNotIn(test.key.encode(), log, "Credential printed to terminal")


@contextmanager
def models(test, pages, protocol="chat"):
    requests = []
    checks = []

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_GET(self):
            requests.append(self.path)
            if protocol == "messages":
                checks.append(self.headers.get("x-api-key") == test.key
                              and not self.headers.get("authorization")
                              and self.headers.get("anthropic-version") == "2023-06-01")
            else:
                checks.append(self.headers.get("authorization") == "Bearer " + test.key)
            value = pages.get(self.path, 404)
            if isinstance(value, int):
                self.send_response(value)
                self.send_header("Location", "/alternate")
                self.end_headers()
                return
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.end_headers()
            self.wfile.write(json.dumps(value).encode())

    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        worker = threading.Thread(target=server.serve_forever, args=(.02,), daemon=True)
        worker.start()
        try:
            base = f"http://127.0.0.1:{server.server_port}"
            args = ["init", "--key-env", "TEST_AGENT_SECRET", "--provider", protocol, "--base-url", base]
            yield args, requests
        finally:
            server.shutdown()
            worker.join()
            test.assertTrue(all(checks), "Incorrect authentication on models endpoint")


class Terminal(unittest.TestCase):
    setUp = cli.LocalAgent.setUp
    configure = cli.LocalAgent.configure
    cli = cli.LocalAgent.cli

    def test_root_fallback_uses_list_first_and_never_echoes_a_secret(self):
        pages = {"/models": {"models": [self.key, {"name": "parrot"}, "parrot", "wren"]}}
        with models(self, pages) as (args, paths):
            self.assertEqual(self.cli(*args)[0]["model"], "parrot")
            self.assertEqual(paths, ["/v1/models", "/models"])
            self.assertEqual([e["id"] for e in self.cli("models")[0]["models"]], ["parrot", "wren"])
            paths.clear()
            self.cli(*args, "--model", "manual")
            self.assertEqual(paths, [])

    def test_paginated_native_models_keep_gateway_path_and_limits(self):
        pages = {
            "/gateway/v1/models": {"data": [{"id": "a", "max_output_tokens": 34567}],
                                   "has_more": True, "last_id": "a"},
            "/gateway/v1/models?after_id=a": {"data": [{"id": "b"}], "has_more": False},
        }
        for protocol in ("messages", "messages-bearer"):
            with models(self, pages, protocol) as (args, paths):
                args[-1] += "/gateway/v1/messages"
                self.assertEqual(self.cli(*args)[0]["model"], "a")
                self.assertEqual(paths, list(pages))
                self.assertEqual(json.loads((self.home / "config.json").read_text())["max_output"], 34567)
                self.assertEqual(len(self.cli("models")[0]["models"]), 2)

    def test_public_limits_supplement_provider_results_and_aliases_stay_selectable(self):
        page={"/v1/models":{"data":[
            {"id":"claude-opus-5-6", "context_window":262144},
            {"id":"tenant-alias", "context_length":50000},
            {"id":"other", "max_tokens":"4096","pricing":{"prompt":"0.000005","completion":"0.000017"}},
        ]}}
        with models(self,page,"messages") as (args,paths):
            self.assertEqual(self.cli(*args)[0]["model"],"claude-opus-5-6")
            self.assertEqual(json.loads((self.home/"config.json").read_text())["max_output"],128000)
            result=self.cli("models")[0]["models"]
            self.assertEqual(result[0]["context_window"],262144)
            self.assertEqual(result[0]["context_window_source"],"provider")
            self.assertEqual(result[0]["max_output_source"],"bundled")
            self.assertEqual(result[0]["pricing"]["input"],4)
            self.assertEqual(result[1]["id"],"tenant-alias")
            self.assertNotIn("pricing",result[1])
            self.assertIsNone(result[1]["max_output"])
            self.assertEqual(result[2]["max_output"],4096)
            self.assertAlmostEqual(result[2]["pricing"]["output"],17)
            paths.clear()
            self.cli(*args, "--model", "claude-opus-5.5")
            self.assertEqual(paths,[])
            self.cli(*args, "--model","tenant-alias","--max-output","777","--context-window","8192")
            details=json.loads((self.home/"model-details.json").read_text())
            self.assertEqual(details["model"]["context_window"],8192)
            self.assertNotIn(self.key, json.dumps(details))

    def test_terminal_picks_from_list_and_only_prompts_if_unavailable(self):
        with models(self, {"/v1/models": {"data": ["first", "second"]}}) as (args, paths):
            with terminal(self, *args) as (expect, _, proc, log):
                expect("Select model")
                expect("Selected second", "\x1b[B\r")
                self.assertEqual(proc.wait(timeout=4), 0)
                self.assertNotIn(b"Model ID", log)
                self.assertEqual(paths, ["/v1/models"])
        with models(self, {"/v1/models": 302}) as (args, paths):
            with terminal(self, *args) as (expect, _, proc, _):
                expect("Model ID")
                expect("configured", "local-test\r")
                self.assertEqual(proc.wait(timeout=4), 0)
                self.assertEqual(paths, ["/v1/models"])

    def test_tui_permissions_paste_paths_resize_stream_and_history(self):
        release = threading.Event()

        def delayed():
            release.wait(10)
            return cli.packet({"content": " finish"}, "stop")

        usage = {"choices": [], "usage": {"prompt_tokens": 31, "completion_tokens": 25}}
        first = [cli.packet({"content": "partial output " + "x" * 80}), delayed, usage, "[DONE]"]
        second = [cli.packet({"content": "OKSECOND"}, "stop"), usage, "[DONE]"]
        with cli.gateway(self.key, [first, second]) as (url, seen):
            self.configure(url)
            try:
                with terminal(self) as (expect, size, proc, _):
                    expect("What would you like to do?")
                    expect("Permissions", "\x1b[Z")
                    expect("Run as you", "\x1b[A")
                    expect("! Full access", "\r")
                    expect("input.txt", "/Users/test/input.txt")
                    expect("中文", "\x1b[200~\n\t中文\x1b[201~")
                    expect("partial output", "\r")
                    self.assertEqual(len(seen), 1)
                    size(43, 16)
                    expect("new draft", "\x1b[200~new draft\x1b[201~")
                    size(96, 29)
                    release.set()
                    expect("56 tokens")
                    expect("Permissions", "\x1b[Z")
                    expect("Public web", "\x1b[B")
                    expect("new draft", "\r")
                    expect("OKSECOND", "\r")
                    expect("Permissions", "\x1b[Z")
                    expect("new draft", "\x1b")
                    expect("\x1b[?1049l", "\x04\x04")
                    self.assertEqual(proc.wait(timeout=4), 0)
            finally:
                release.set()
            self.assertEqual(len(seen), 2)
            self.assertIn("computer", [t["function"]["name"] for t in seen[0]["tools"]])
            self.assertNotIn("computer", [t["function"]["name"] for t in seen[1]["tools"]])
            history = self.cli("history")[0]["history"]
            self.assertEqual(history[0]["request"], "/Users/test/input.txt\n\t中文")
            self.assertTrue(history[0]["answer"].endswith("finish"))
            self.assertEqual(history[1]["request"], "new draft")
            self.assertEqual(history[1]["answer"], "OKSECOND")


if __name__ == "__main__":
    unittest.main()

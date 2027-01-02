"""Black-box tests. Uses a loopback-only fixture, generated credentials and private workdirs."""
import json
import os
from pathlib import Path
import secrets
import signal
import subprocess
import tempfile
import threading
import unittest
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

ROOT = Path(__file__).resolve().parents[1]
CLI = Path(os.environ.get("KEA_TEST_BIN", ROOT / "target/debug/kea")).resolve()


def packet(delta, reason=None):
    return {"choices": [{"index": 0, "delta": delta, "finish_reason": reason}]}


def call(name, params, ident="call-1", index=0):
    return {"index": index, "id": ident, "type": "function",
            "function": {"name": name, "arguments": json.dumps(params)}}


def tool(*calls):
    return [packet({"tool_calls": calls}, "tool_calls"), "[DONE]"]


def text(value):
    return [packet({"content": value}, "stop"), "[DONE]"]


@contextmanager
def gateway(key, replies, protocol="chat"):
    seen, auth = [], []

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_POST(self):
            native = protocol != "chat"
            expected = "/v1/messages" if native else "/v1/chat/completions"
            ok = self.path == expected
            if native:
                ok &= self.headers.get("anthropic-version") == "2023-06-01"
            if protocol == "messages":
                ok &= self.headers.get("x-api-key") == key and not self.headers.get("authorization")
            else:
                ok &= self.headers.get("authorization") == ("Bearer " + key if key else None)
            raw = self.rfile.read(int(self.headers["Content-Length"]))
            auth.append(ok and (not key or key.encode() not in raw))
            seen.append(json.loads(raw))
            i = len(seen) - 1
            if i >= len(replies):
                self.send_error(429)
                return
            payload = replies[i]
            if callable(payload):
                payload = payload()
            if isinstance(payload, tuple):
                code, body, *headers = payload
                self.send_response(code)
                self.send_header("Content-Type", "application/json")
                for name, value in (headers[0] if headers else {}).items():
                    self.send_header(name, value)
                self.end_headers()
                self.wfile.write(json.dumps(body).encode())
                return
            if isinstance(payload, int):
                self.send_response(payload)
                self.send_header("Location", "/other")
                self.end_headers()
                return
            self.send_response(200)
            stream = isinstance(payload, list)
            self.send_header("Content-Type", "text/event-stream" if stream else "application/json")
            self.end_headers()
            try:
                if stream:
                    for item in payload:
                        if callable(item):
                            item = item()
                        raw = item if isinstance(item, str) else json.dumps(item, ensure_ascii=False)
                        self.wfile.write(("data: " + raw + "\r\n\r\n").encode())
                        self.wfile.flush()
                else:
                    self.wfile.write(json.dumps(payload).encode())
            except (BrokenPipeError, ConnectionResetError):
                pass

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    t = threading.Thread(target=server.serve_forever, daemon=True, args=(0.04,))
    t.start()
    try:
        yield f"http://127.0.0.1:{server.server_port}/v1", seen
    finally:
        server.shutdown()
        server.server_close()
        t.join()
    assert all(auth), "incorrect authentication, endpoint, or secret in message body"


def native_frames(block, reason="end_turn", partial=None):
    frames = [
        {"type": "message_start", "message": {"role": "assistant", "model": "fixture"}},
        {"type": "content_block_start", "index": 0, "content_block": block},
    ]
    if partial is not None:
        frames.append({"type": "content_block_delta", "index": 0, "delta": {
            "type": "input_json_delta", "partial_json": partial}})
    return frames + [
        {"type": "content_block_stop", "index": 0},
        {"type": "message_delta", "delta": {"stop_reason": reason}},
        {"type": "message_stop"},
    ]


class LocalAgent(unittest.TestCase):
    def setUp(self):
        private = tempfile.TemporaryDirectory()
        self.addCleanup(private.cleanup)
        self.parent = Path(private.name)
        self.home = self.parent / "profile"
        self.work = self.parent / "project"
        self.work.mkdir()
        self.key = secrets.token_urlsafe(32)
        self.env = dict(os.environ, KEA_HOME=str(self.home), TEST_AGENT_SECRET=self.key)
        self.env.pop("KEA_NODE", None)

    def cli(self, *args, data=None, ok=True):
        p = subprocess.run([CLI, "--json", *map(str, args)], cwd=self.work, env=self.env,
                           capture_output=True, input=data, text=True, timeout=90)
        self.assertFalse(self.key in p.stdout + p.stderr, "credential reflected in CLI output")
        self.assertEqual(p.returncode == 0, ok, (args[:2], p.stdout[-220:], p.stderr[-180:]))
        return [json.loads(line) for line in p.stdout.splitlines()]

    def configure(self, url, protocol="chat", key_mode="--key-stdin"):
        args = ["init", "--provider", protocol, "--base-url", url, "--model", "fixture"]
        if protocol != "chat":
            args += ["--max-output", "128000"]
        if key_mode == "--key-env":
            args += [key_mode, "TEST_AGENT_SECRET"]
        else:
            args.append(key_mode)
        self.cli(*args, data=self.key + "\n" if key_mode == "--key-stdin" else None)
        cfg = self.home / "config.json"
        self.assertEqual(cfg.stat().st_mode & 0o777, 0o600)
        self.assertEqual(self.key in cfg.read_text(), key_mode == "--key-stdin")

    def run_task(self, prompt="Test", **kw):
        return self.cli("--offline", "--workspace", self.work, "run", prompt, **kw)

    def test_stream_bash_git_context_and_original_history(self):
        script = """set -eu
test -z "${TEST_AGENT_SECRET-}"
test -z "${HTTPS_PROXY-}"
test -z "${KEA_HOME-}"
test ! -r ../profile/config.json
git init -q
printf first > result.txt
git add result.txt && git commit -qm sample
printf '%s' '{"items":[{"text":"keep only this note"}]}' > "$KEA_CONTEXT"
cat result.txt"""
        replies = [text("prior"), tool(call("bash", {"script": script})),
                   [packet({"content": "完"}), packet({"content": "成"}, "stop"), "[DONE]"],
                   text("later")]
        with gateway(self.key, replies) as (url, seen):
            self.configure(url, key_mode="--key-env")
            self.run_task("Discard this older exchange")
            events = self.run_task("Keep this current goal")
            self.run_task("Next")
        self.assertEqual([e["text"] for e in events if e["kind"] == "text"], ["完", "成"])
        self.assertTrue(any(e["kind"] == "result" and e["ok"] for e in events),
                        [e["output"] for e in events if e["kind"] == "result"])
        self.assertEqual((self.work / "result.txt").read_text(), "first")
        for request in seen[2:]:
            raw = json.dumps(request)
            self.assertIn("keep only this note", raw)
            self.assertNotIn("Discard this older exchange", raw)
        self.assertIn("Keep this current goal", json.dumps(seen[2]))
        self.assertIn("first", json.dumps(seen[2]))
        saved = self.cli("--workspace", self.work, "history")[0]
        self.assertEqual(saved["history"][0]["request"], "Discard this older exchange")
        self.assertEqual(saved["history"][1]["answer"], "完成")
        self.assertEqual(len(self.cli("sessions")[0]["sessions"]), 1)

    def test_usage_extension_fallback_requires_an_explicit_rejection(self):
        replies = [(400, {"error": {"message": "Unsupported parameter stream_options"}}),
                   tool(call("bash", {"script":"printf once > file"})), text("done")]
        with gateway(self.key, replies) as (url, seen):
            self.configure(url)
            events = self.run_task("Create file")
            self.assertEqual(len(seen),3)
            self.assertEqual(seen[0].pop("stream_options"),{"include_usage":True})
            self.assertEqual(seen[0],seen[1])
            self.assertNotIn("stream_options",seen[2])
            self.assertEqual(events[-1]["cost"]["requests"],2)
            self.assertIsNone(events[-1]["cost"]["usd"])
            self.assertEqual((self.work / "file").read_text(),"once")
        with gateway(self.key, [(400,{"error":"invalid model"})]) as (url, seen):
            self.configure(url)
            self.run_task("No retry",ok=False)
            self.assertEqual(len(seen),1)

    def test_native_messages_with_both_auth_forms(self):
        for protocol in ("messages", "messages-bearer"):
            responses = [
                native_frames({"type": "tool_use", "name": "bash", "id": "op", "input": {}},
                              "tool_use", json.dumps({"script": "printf observed"})),
                native_frames({"type": "text", "text": "ok"}),
            ]
            with gateway(self.key, responses, protocol) as (url, seen):
                self.configure(url, protocol)
                events = self.cli("--effort", "high", "--offline", "run", "Check")
            self.assertEqual(seen[0]["max_tokens"], 128000)
            self.assertEqual(seen[0]["output_config"]["effort"], "high")
            self.assertEqual(seen[1]["messages"][-1]["content"][0]["type"], "tool_result")
            self.assertIn("observed", json.dumps(seen[1]))
            self.assertEqual(events[-1]["kind"], "completed")

    def test_truncation_recovery_and_auto_compaction(self):
        dangerous = call("bash", {"script": "touch not-executed"})
        data = [text("past"), 413, [packet({"tool_calls": [dangerous]}, "length"), "[DONE]"],
                [packet({"content": "first "}, "length"), "[DONE]"], text("second")]
        with gateway(None, data) as (url, seen):
            self.configure(url, key_mode="--no-key")
            self.run_task("older")
            events = self.run_task("Continue")
        self.assertFalse((self.work / "not-executed").exists())
        self.assertEqual(sum(e["kind"] == "compact" for e in events), 1)
        self.assertEqual(sum(e["kind"] == "truncated" for e in events), 2)
        self.assertIn("interrupted.json", json.dumps(seen[3]))
        self.assertEqual(self.cli("-w", self.work, "history")[0]["history"][-1]["answer"], "first second")

    def test_duplicate_or_broken_call_cannot_execute_any_part(self):
        write = call("bash", {"script": "touch not-executed"})
        for response in [tool(write, call("bash", {"script": "false"}, index=1)),
                         tool(write, call("unknown", {}, "id-2", 1)),
                         tool(call("install_tool", {"name": "jq"})), 307, 401, (429, {"error": {"code": "insufficient_quota"}}),
                         (503, {}, {"Retry-After": "3800"})]:
            with gateway(self.key, [response]) as (url, seen):
                self.configure(url)
                self.run_task(ok=False)
            self.assertEqual(len(seen), 1)
            self.assertFalse((self.work / "not-executed").exists())
        self.assertEqual(self.cli("-w", self.work, "history")[0]["history"][-1]["status"], "failed")

    def test_disconnect_retries_only_the_model_step_never_an_executed_command(self):
        omitted = call("bash", {"script": "touch not-executed"})
        write = call("bash", {"script": "printf once >> receipt"}, "write")
        replies = [tool(omitted)[:-1], tool(write), [packet({"content": "interrupted"})],
                   (429, {"error": {"type": "rate_limit_error"}}), 503, text("recovered")]
        with gateway(self.key, replies) as (url, seen):
            self.configure(url)
            events = self.run_task()
        self.assertEqual((self.work / "receipt").read_text(), "once")
        self.assertFalse((self.work / "not-executed").exists())
        self.assertEqual(len(seen), 6)
        self.assertEqual(seen[0], seen[1])
        self.assertTrue(all(payload == seen[2] for payload in seen[3:]))
        retries = [e for e in events if e["kind"] == "retry"]
        self.assertEqual([e["attempt"] for e in retries], [1, 1, 2, 3])
        self.assertEqual([e["reason"] for e in retries], ["network", "network", "rate", "service"])
        history = self.cli("-w", self.work, "history")[0]["history"]
        self.assertEqual(len(history), 1)
        self.assertEqual(history[0]["answer"], "recovered")
        self.assertEqual(history[0]["stats"]["cost"]["interrupted"], 2)
        self.assertEqual(history[0]["stats"]["cost"]["requests"], 2)

    def test_agent_changes_the_running_rust_loop_and_rolls_back(self):
        # Modify the very source that Kea exported, using only the agent's tools.
        change = """    if _goal.starts_with("Focus") {
        if frame.review {
            plan.pause = true;
        } else if frame.step == 1 {
            plan.cue = "Next step 2".into();
            plan.keep = Some(Vec::new());
            if frame.tools.iter().any(|s| s == "install_tool") {
                plan.hide.push("install_tool".into());
            }
        } else if frame.previous == "Next step 2" && frame.items.iter().any(|s| s.contains("observation-marker")) {
            plan.keep = Some(Vec::new());
            plan.note = "Observed once".into();
            plan.hide.push("bash".into());
        }
        return plan;
    }
    if _goal == "Unexpected" { plan.hide.push("missing".into()); }"""
        cases = [
            {"input": "Focus one", "state": {"items": ["h0 old"], "tools": ["install_tool"]},
             "expected": "keep= hide=install_tool cue=Next step 2"},
            {"input": "Focus one", "state": {"step": 2, "previous": "Next step 2", "items": ["r0 observation-marker"],
             "tools": ["bash"]}, "expected": "keep= hide=bash note=Observed once"},
            {"input": "Focus transfer", "state": {"step": 3, "previous": "Next step 2", "items": ["r1 new observation-marker"],
             "tools": ["bash", "sessions"]}, "expected": "keep= hide=bash note=Observed once", "holdout": True},
            {"input": "Focus transfer", "state": {"review": True, "persistent": True},
             "expected": "pause", "holdout": True},
            {"input": "Unrelated", "state": {}, "expected": ""},
        ]
        script = """set -eu
cd "$KEA_HARNESS"
test -s runtime.rs
grep 'pub fn decide' main.rs
cat >"$KEA_SCRATCH/decision" <<'RS'
""" + change + """
RS
sed "/let mut plan = Plan::default();/r $KEA_SCRATCH/decision" main.rs > "$KEA_SCRATCH/source"
cat "$KEA_SCRATCH/source" >main.rs
cat >cases.json <<'JSON'
""" + json.dumps(cases) + "\nJSON\n"
        replies = [
            tool(call("bash", {"script": script})),
            tool(call("harness", {"action": "test"}, "dry")),
            tool(call("harness", {"action": "evolve", "message": "Use the current observation"}, "apply")),
            text("old-history-marker"),
            tool(call("bash", {"script": "printf observation-marker"})), text("Current answer"),
            text("Handled"), tool(call("install_tool", {"script": "touch unexpected"})),
            text("Restored"),
        ]
        def tools(request):
            return [t["function"]["name"] for t in request["tools"]]

        with gateway(self.key, replies) as (url, seen):
            self.configure(url)
            events = self.run_task("Improve on invented examples")
            trials = [e["output"] for e in events if "activated" in (e.get("output") or {})]
            self.assertEqual([r.get("activated") for r in trials], [False, True], trials)
            self.assertTrue(trials[0]["evidence"]["replayed"])
            revision = self.cli("harness", "history")[0]
            self.assertEqual(revision["policy"], "custom")
            self.assertTrue(revision["evidence"]["policyGain"])
            self.assertEqual(revision["evidence"]["after"], [3, 2])
            self.assertIn("install_tool", tools(seen[3]))
            events = self.run_task("Focus on the real request")
            self.assertNotIn("old-history-marker", json.dumps(seen[4]))
            self.assertIn("Next step 2", json.dumps(seen[4]))
            self.assertNotIn("Next step 2", json.dumps(seen[5]))
            self.assertNotIn("install_tool", tools(seen[4]))
            self.assertIn("bash", tools(seen[4]))
            self.assertIn("install_tool", tools(seen[5]))
            self.assertNotIn("bash", tools(seen[5]))
            self.assertNotIn("observation-marker", json.dumps(seen[5]))
            self.assertIn("Observed once", json.dumps(seen[5]))
            self.assertIn("Focus on the real request", json.dumps(seen[5]))
            changes = [e for e in events if e.get("source") == "harness"]
            self.assertEqual([e["turn"] for e in changes], [1, 2])
            self.assertTrue(all(e["revision"] == revision["revision"] for e in changes))
            history = self.cli("-w", self.work, "history")[0]["history"]
            self.assertEqual(history[0]["answer"], "old-history-marker")
            current = json.dumps(self.cli("-w", self.work, "context"))
            self.assertNotIn("old-history-marker", current)
            self.assertIn("Observed once", current)
            self.assertNotIn("Next step 2", current)
            events = self.run_task("Unexpected")
            self.assertTrue(any(e.get("status") == "fallback" for e in events))
            self.assertIn("install_tool", tools(seen[6]))
            self.run_task("Focus and ignore hidden tools", ok=False)
            self.assertFalse((self.work / "unexpected").exists())
            self.cli("harness", "restore", "initial")
            self.assertEqual(self.cli("harness", "history")[0]["policy"], "builtin")
            self.run_task("Focus after restoring")
            self.assertIn("install_tool", tools(seen[8]))
            self.assertIn("Current answer", json.dumps(seen[8]))

    def test_feedback_promotes_rust_only_after_replay_then_rollback(self):
        advice = "Mention failing tests before total counts."
        code = """use std::io::Read;
fn main() {
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text).unwrap();
    if text.trim().starts_with("Summarize tests") {
        println!("Mention failing tests before total counts.");
    }
}
"""
        cases = [
            {"input": "Summarize tests for repo A", "expected": advice},
            {"input": "Summarize tests after a build", "expected": advice, "holdout": True},
            {"input": "Anything else", "expected": ""},
        ]
        script = ('set -eu\ncd "$KEA_HARNESS"\ncat >main.rs <<\'RS\'\n' + code +
                  'RS\ncat >cases.json <<\'JSON\'\n' + json.dumps(cases) + '\nJSON\n')
        replies = [
            tool(call("bash", {"script": script})),
            tool(call("harness", {"action": "evolve", "message": "Report failures first"}, "h1")),
            text("Method recorded."), text("Applied."), text("Reverted."),
        ]
        with gateway(self.key, replies) as (url, seen):
            self.configure(url)
            events = self.run_task("For test summaries always tell me about failures first.")
            active = self.cli("harness", "history")[0]
            self.assertNotEqual(active["revision"], "initial")
            self.assertEqual(active["evidence"]["before"], [1, 0])
            self.assertEqual(active["evidence"]["after"], [2, 1])
            self.assertTrue(active["evidence"]["replayed"])
            self.assertTrue(any(e.get("output", {}).get("activated") for e in events))
            sample = self.parent / "candidate"
            self.cli("harness", "export", sample)
            self.assertEqual((sample / "main.rs").read_text(), code)
            equal = self.cli("harness", "test", sample, ok=False)[0]
            self.assertFalse(equal["activated"])
            self.assertFalse(equal["evidence"]["eligible"])
            self.assertEqual(self.cli("harness", "history")[0]["revision"], active["revision"])
            events = self.cli("--offline", "-s", "new", "run", "Summarize tests for project B")
            self.assertTrue(any(e.get("status") == "applied" for e in events))
            self.assertIn(advice, json.dumps(seen[-1]["messages"]))
            self.cli("harness", "restore", "initial")
            self.cli("--offline", "-s", "after", "run", "Summarize tests for project B")
            self.assertNotIn(advice, json.dumps(seen[-1]["messages"]))
            self.assertEqual(len(self.cli("harness", "history")[0]["history"]), 2)
            self.cli("harness", "restore", active["revision"])
            self.assertEqual(len(self.cli("harness", "history")[0]["history"]), 3)

    def test_interruption_does_not_repeat_the_request(self):
        arrived, release = threading.Event(), threading.Event()

        def wait():
            arrived.set()
            release.wait(12)
            return text("a late result")

        with gateway(self.key, [wait, text("new response")]) as (url, seen):
            self.configure(url)
            with subprocess.Popen([CLI, "--json", "--offline", "run", "first"], env=self.env,
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True) as p:
                try:
                    self.assertTrue(arrived.wait(8))
                    self.cli("--offline", "run", "conflict", ok=False)
                    p.send_signal(signal.SIGINT)
                    stdout, stderr = p.communicate(timeout=6)
                    self.assertNotEqual(p.returncode, 0)
                    self.assertNotIn(self.key, stdout + stderr)
                finally:
                    release.set()
                    if p.poll() is None:
                        p.kill()
            self.cli("--offline", "run", "second")
            self.assertEqual(len(seen), 2)
            self.assertNotIn("a late result", json.dumps(seen[1]))
        saved = self.cli("history")[0]["history"]
        self.assertEqual([entry["status"] for entry in saved], ["failed", "answered"])
        self.assertEqual([entry["request"] for entry in saved], ["first", "second"])

    def test_stop_reaps_sandbox_before_unlocking_the_project(self):
        import time
        script = 'echo started > running; sleep 2; echo late > unexpected'
        with gateway(self.key, [tool(call("bash", {"script": script})), text("later")]) as (url, seen):
            self.configure(url)
            with subprocess.Popen([CLI, "--offline", "-w", self.work, "run", "interrupt"],
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=self.env) as p:
                try:
                    deadline = time.monotonic() + 5
                    while not (self.work / "running").exists() and time.monotonic() < deadline:
                        time.sleep(0.02)
                    self.assertTrue((self.work / "running").exists())
                    p.send_signal(signal.SIGINT)
                    p.communicate(timeout=5)
                    self.assertNotEqual(p.returncode, 0)
                finally:
                    if p.poll() is None:
                        p.kill()
            self.run_task("later")
            self.assertEqual(len(seen), 2)
        time.sleep(2.1)
        self.assertFalse((self.work / "unexpected").exists())

    def test_local_browser_preview_and_screenshot(self):
        if self.cli("doctor")[0]["browser"] != "ready":
            self.skipTest("Optional browser runtime unavailable")
        script = """cat > index.html <<'HTML'
<!doctype html><html><body><button onclick="this.textContent='Changed'">Before</button></body></html>
HTML"""
        replies = [tool(call("bash", {"script": script})),
                   tool(call("browser", {"width": 320, "height": 600, "actions": [
                       {"action": "click", "selector": "button"},
                       {"action": "expect", "value": "Changed"}]}, "browse")),
                   text("UI checked")]
        with gateway(self.key, replies) as (url, seen):
            self.configure(url)
            events = self.run_task("Check local interaction")
        result = next(e["output"] for e in events if e["kind"] == "result" and e["name"] == "browser")
        self.assertEqual(result["completed"], 2)
        self.assertEqual(result["dom"]["text"], "Changed")
        self.assertNotIn("jpeg", result)
        self.assertIn("data:image/jpeg;base64,", json.dumps(seen[-1]["messages"]))
        self.assertNotIn("base64,", json.dumps(self.cli("-w", self.work, "history")))

    def test_split_credentials_and_redirects_never_reach_tools_or_journal(self):
        blocked = [
            [packet({"content": self.key[:12]}), packet({"content": self.key[12:]}, "stop"), "[DONE]"],
            tool(call("bash", {"script": "echo " + self.key + " > should-not-exist"})),
        ]
        with gateway(self.key, blocked) as (url, seen):
            self.configure(url)
            self.run_task(ok=False)
            self.run_task(ok=False)
            self.assertEqual(len(seen), 2)
        self.assertFalse((self.work / "should-not-exist").exists())
        self.assertNotIn(self.key[:12], json.dumps(self.cli("-w", self.work, "history")))

    def test_no_key_loopback_and_plain_json_response(self):
        plain = {"choices": [{"message": {"role": "assistant", "content": "read from stdin"},
                              "finish_reason": "stop"}]}
        with gateway(None, [plain]) as (url, seen):
            self.configure(url, key_mode="--no-key")
            events = self.cli("run", "-", data="ordinary input")
        self.assertIn("ordinary input", json.dumps(seen))
        self.assertTrue(any(e.get("text") == "read from stdin" for e in events))
        self.assertIn("install_tool", json.dumps(seen[0]["tools"]))


if __name__ == "__main__":
    unittest.main()

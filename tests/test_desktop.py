"""Exercise the desktop pipe as a separate process. Use only ephemeral local models."""
import json
import os
from pathlib import Path
import re
import secrets
import subprocess
import tempfile
import threading
import time
import unittest
import urllib.error
import urllib.request

from test_cli import CLI, call, gateway, packet, text, tool


def verdict(decision, reason="Reviewed against the request."):
    return text(json.dumps({"decision": decision, "reason": reason}))


class Desktop(unittest.TestCase):
    def setUp(self):
        private = tempfile.TemporaryDirectory()
        self.addCleanup(private.cleanup)
        self.root = Path(private.name)
        self.home = self.root / "private"
        self.project = self.root / "demo"
        self.project.mkdir()
        self.key = secrets.token_urlsafe(32)
        self.replies = []
        url, self.seen = self.enterContext(gateway(self.key, self.replies))
        self.cfg = dict(baseUrl=url, secret=self.key, channel="demo", label="Local", provider="chat",
                        model="fixture", models=[dict(id="fixture", context_window=64000),
                                                dict(id="other", context_window=96000,efforts=["low","medium"])])
        self.access = "sandbox"
        self.start()

    def start(self, allow_surface=False):
        self.process = subprocess.Popen(
            [CLI, "web", "--json", "--no-open", "--desktop", "--session", "demo",
             "--workspace", str(self.project)], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=subprocess.PIPE, text=True, cwd=self.project, env={**os.environ, "KEA_HOME": str(self.home),
                "KEA_DESKTOP_SURFACE": "1" if allow_surface else "0"})
        self.addCleanup(self.close, self.process)
        first = self.control(self.cfg)
        self.assertEqual(first["kind"], "listening")
        self.url = first["url"]
        with urllib.request.urlopen(self.url, timeout=8) as response:
            self.nonce = re.search(r'data-session="([^"]+)"', response.read().decode()).group(1)
        self.access = "sandbox"

    def close(self, proc):
        if proc.stdin.closed:
            return
        proc.stdin.close()
        try:
            proc.wait(timeout=12)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()
            raise
        finally:
            log = proc.stdout.read() + proc.stderr.read()
            proc.stdout.close()
            proc.stderr.close()
            self.assertNotIn(self.key, log)
        self.assertEqual(proc.returncode, 0)
        self.assertFalse((self.home / "config.json").exists())

    def control(self, value):
        self.process.stdin.write(json.dumps(value)+"\n")
        self.process.stdin.flush()
        return self.response()

    def response(self):
        msg = self.process.stdout.readline()
        self.assertNotIn(self.key, msg)
        self.assertTrue(msg, "Missing acknowledgement")
        return json.loads(msg)

    def request(self, path, payload=None, rejected=False):
        headers = {"Origin": self.url.rstrip("/"), "X-KEA-Local": self.nonce,
                   "Content-Type": "application/json", "Sec-Fetch-Site": "same-origin"}
        body = None if payload is None else json.dumps(payload).encode()
        req = urllib.request.Request(self.url+"api/"+path, body, headers)
        try:
            with urllib.request.urlopen(req, timeout=8) as response:
                line = response.readline().decode()
            self.assertFalse(rejected, "An invalid operation was accepted")
            self.assertNotIn(self.key, line)
            return json.loads(line)
        except urllib.error.HTTPError as exc:
            exc.close()
            if not rejected:
                raise
            self.assertIn(exc.code, [400, 409, 422])

    def action(self, kind, rejected=False, **fields):
        accepted = self.request("action/demo", {"kind": kind, **fields}, rejected)
        if not rejected:
            self.assertTrue(accepted["accepted"])
            if kind == "access":
                self.access = fields["access"]

    def send(self, prompt="Check this request."):
        ident = secrets.token_hex(16)
        self.action("send", text=prompt, id=ident, access=self.access)
        return ident

    def snapshot(self):
        return self.request("stream/demo")

    def wait(self, predicate=lambda s: s["active"] is None):
        end = time.monotonic() + 18
        while time.monotonic() < end:
            snap = self.snapshot()
            if predicate(snap):
                return snap["history"][-1]
            time.sleep(.035)
        self.fail("No expected receipt. Provider calls = "+str(len(self.seen)))

    def test_only_the_parent_can_set_channel_or_restore_learning(self):
        initial = self.snapshot()
        self.assertEqual(initial["channel"], "Local")
        self.assertEqual(initial["contextWindow"], 64000)
        self.assertFalse(initial["harnessGuarded"])
        self.assertEqual(self.control({**self.cfg, "baseUrl": "http://remote.example/v1"})["kind"], "rejected")
        self.assertEqual(self.snapshot()["contextWindow"], 64000)
        self.action("access", access="approve", baseUrl="malformed", rejected=True)
        tested = {**self.cfg, "protection": "tested",
                  "reports": [dict(model="fixture", effort="high", risk=False, passed=True)]}
        self.assertEqual(self.control(tested)["kind"], "updated")
        self.assertTrue(self.snapshot()["harnessGuarded"])
        self.action("effort", effort="high")
        self.assertFalse(self.snapshot()["harnessGuarded"])
        self.assertIn("other", json.dumps(self.request("models")))
        self.action("model", id="other")
        self.assertEqual(self.response(), {"kind":"selected", "channel":"demo", "model":"other"})
        self.assertTrue(self.snapshot()["harnessGuarded"])
        self.assertEqual(self.snapshot()["contextWindow"], 96000)
        self.assertEqual(self.snapshot()["effort"], "auto")
        self.assertFalse(self.seen)

    def test_learning_guard_uses_latest_check_during_a_turn(self):
        arrived = threading.Event()
        release = threading.Event()
        def candidate():
            arrived.set()
            release.wait(10)
            return tool(call("harness", {"action":"evolve", "message":"Try the candidate"}))
        self.replies.extend([candidate, text("Kept the earlier method.")])
        self.send("Try improving the method.")
        try:
            self.assertTrue(arrived.wait(6))
            guarded = {**self.cfg, "protection": "failures",
                       "reports": [dict(model="fixture", effort="auto", risk=True, passed=False)]}
            self.assertEqual(self.control(guarded)["kind"], "updated")
            self.assertTrue(self.snapshot()["harnessGuarded"])
        finally:
            release.set()
        entry = self.wait()
        self.assertEqual(entry["status"], "answered")
        self.assertEqual(len(self.seen), 2)
        self.assertIn("activation is paused", self.seen[-1]["messages"][-1]["content"])
        self.assertIn("Kept the earlier method.", entry["answer"])

    def test_quota_does_not_retry_even_when_provider_returns_a_rate_limit(self):
        self.replies.extend([(429, {"error":{"code":"rate_limit_exceeded","type":"usage_limit_reached"}}),
                             text("Separate request.")])
        self.send()
        entry = self.wait()
        self.assertEqual(entry["status"], "failed")
        self.assertFalse(any(e["kind"] == "retry" for e in entry["events"]))
        self.assertEqual(len(self.seen), 1)
        self.send("New task")
        self.assertEqual(self.wait()["answer"], "Separate request.")

    def test_cancel_destroys_background_target_and_late_frame_is_inert(self):
        self.close(self.process)
        self.start(allow_surface=True)
        self.action("access", access="full")
        self.replies.append(tool(call("computer", {"action":"browse","value":"https://test.invalid/"})))
        ident = self.send("Open only the test board.")
        request = self.response()
        self.assertEqual(request["kind"], "surface")
        self.assertEqual(request["command"]["action"], "browse")
        self.assertNotIn(self.key, json.dumps(request))
        self.assertNotIn("id", request["command"])
        self.action("stop", id=ident)
        self.assertEqual(self.response(), dict(kind="surface", window=request["window"], close=True))
        self.wait()
        self.process.stdin.write(json.dumps({"surfaceReply":request["id"], "result":{"text":"obsolete"}})+"\n")
        self.process.stdin.flush()
        self.assertEqual(self.control(self.cfg)["kind"], "updated")
        self.assertNotIn("obsolete",json.dumps(self.snapshot()))
        self.replies.extend([tool(call("computer", {"action":"observe","window":"web"})),text("New window needed.")])
        self.send("Try to inspect the expired background window.")
        done = self.wait()
        self.assertEqual(done["answer"],"New window needed.")
        self.assertIn("browse", self.seen[-1]["messages"][-1]["content"])

    def test_computer_batch_is_authorized_as_one_exact_unit(self):
        self.close(self.process)
        self.start(allow_surface=True)
        self.action("access", access="approve")
        plan = {"action":"batch","window":"web","capture":True,"steps":[
            {"action":"type","value":"synthetic"},
            {"action":"key","value":"enter"},
        ]}
        self.replies.extend([tool(call("computer",plan)),verdict("deny"),text("Skipped.")])
        self.send("Do not submit the order.")
        entry = self.wait()
        review = json.loads(self.seen[1]["messages"][1]["content"])
        self.assertEqual(json.loads(review["proposal"]["function"]["arguments"]),plan)
        self.assertEqual([e["allowed"] for e in entry["events"] if e["kind"]=="approval"],[False])
        self.assertTrue(json.loads(self.seen[-1]["messages"][-1]["content"])["denied"])
        self.assertEqual(self.control(self.cfg)["kind"],"updated")

    def test_desktop_window_pixels_are_transient_and_steps_survive(self):
        self.close(self.process)
        self.start(allow_surface=True)
        self.action("access", access="full")
        self.replies.extend([tool(call("computer",{"action":"browse","capture":True,"value":"https://test.invalid/"})),text("Observed.")])
        self.send("Look at the synthetic board.")
        message = self.response()
        self.assertEqual(message["kind"],"surface")
        # Send a valid channel acknowledgement out of order while the frame is pending.
        self.assertEqual(self.control(self.cfg)["kind"],"updated")
        pixels = "/9j/aW1hZ2UtdGVzdA=="
        reply = {"surfaceReply":message["id"],"result":{"window":"web","text":"Visible label","jpeg":pixels}}
        closed = self.control(reply)
        self.assertTrue(closed["close"])
        self.assertEqual(closed["window"],message["window"])
        entry=self.wait()
        self.assertEqual(entry["answer"],"Observed.")
        self.assertIn(pixels,json.dumps(self.seen[-1]["messages"][-1]))
        self.assertNotIn(pixels,json.dumps(self.request("read/demo/original")))
        self.assertNotIn(pixels,json.dumps(self.request("read/demo/context")))
        for state in self.home.rglob("state.json"):
            self.assertNotIn(pixels,state.read_text())

    def test_approval_sees_only_one_action_and_fails_closed(self):
        self.action("access", access="approve")
        self.replies.extend([
            tool(call("bash", {"script":"printf approved > accepted"})), verdict("approve"),
            tool(call("bash", {"script":"touch forbidden"}, "bad")), verdict("deny"),
            tool(call("bash", {"script":"touch malformed"}, "malformed")), text("OK"),
            text("Finished checking.")])
        self.send("Write the approved file only.")
        entry = self.wait()
        self.assertEqual((self.project / "accepted").read_text(), "approved")
        self.assertFalse((self.project / "forbidden").exists() or (self.project / "malformed").exists())
        self.assertEqual([e["allowed"] for e in entry["events"] if e["kind"] == "approval"], [True,False,False])
        for req in self.seen[1:6:2]:
            self.assertNotIn("tools", req)
            self.assertEqual([m["role"] for m in req["messages"]], ["system","user"])
            self.assertEqual(set(json.loads(req["messages"][1]["content"])), {"goal","permissions","proposal","project"})
        self.assertTrue(json.loads(self.seen[-1]["messages"][-1]["content"])["denied"])

    def test_price_estimates_include_delegation_review_cache_and_changing_tiers_once(self):
        prices = dict(source="provider", input=2, output=10, cache_read=0.5,
                      tiers=[dict(above=100, input=4, output=20, cache_read=1)])
        self.cfg["models"][0]["pricing"] = prices
        self.cfg["subscription"] = True
        self.control(self.cfg)
        self.action("work", work="persistent")

        def metered(reply, n, cached=0):
            reply.insert(-1, {"choices": [], "usage": {"prompt_tokens": n, "completion_tokens": 2,
                          "prompt_tokens_details": {"cached_tokens": cached}}})
            return reply
        self.replies.extend([
            metered(tool(call("bash", {"script": "printf child | kea-model", "model": True})),100,20),
            metered(text("result"),25),metered(text("accepted"),150,40),
            metered(verdict("complete"),35)
        ])
        self.send("Validate the delegation before replying.")
        reply = self.wait()
        self.assertEqual(reply["stats"]["tokens"], 318)
        cost = reply["stats"]["cost"]
        self.assertEqual((cost["requests"], cost["reported"]), (4,4))
        self.assertEqual((cost["inputTokens"],cost["outputTokens"],cost["cacheReadTokens"]),(310,8,60))
        self.assertTrue(cost["equivalent"])
        self.assertAlmostEqual(cost["usd"], (190+70+520+90)/1_000_000)
        self.assertEqual(self.snapshot()["history"][-1]["stats"]["cost"], cost)
        self.assertTrue(all(r["stream_options"]["include_usage"] for r in self.seen))
        self.action("work", work="standard")
        self.replies.append(text("no report"))
        self.send("Another")
        missing = self.wait()["stats"]
        self.assertIsNone(missing["cost"]["usd"])
        self.assertIsNone(missing["tokens"])

    def test_model_limits_do_not_leak_to_another_selection(self):
        self.cfg["models"] = [{"id": "fixture", "max_output": 123, "max_output_source":"manual"},
                              {"id":"other","context_window":8000}]
        self.control({**self.cfg, "maxOutput":123})
        self.request("models")
        self.replies.extend([text("ok"),text("ok")])
        self.action("model", id="other")
        self.send("Use the new selection")
        self.wait()
        self.assertNotIn("max_tokens",self.seen[-1])
        self.action("model",id="fixture")
        self.send("Restore")
        self.wait()
        self.assertEqual(self.seen[-1]["max_tokens"],123)

    def test_completion_checks_retained_followups_without_reading_removed_items(self):
        keep = json.dumps({"items": [{"id": "h1", "text": "User: Case-819\nAssistant: Noted"}]})
        self.replies.extend([
            text("Retired"), text("Noted"),
            tool(call("bash", {"script": "echo dropped-tool-observation"})),
            tool(call("bash", {"script": f"""printf '%s' '{keep}' > "$KEA_CONTEXT" """}, "clean")),
            text("Case-819"), verdict("complete")
        ])
        self.send("Deleted-441")
        self.wait()
        self.send("Case-819")
        self.wait()
        self.action("work", work="persistent")
        self.send("Keep the most recent case only, then return its code.")
        entry = self.wait()
        self.assertEqual(entry["stats"]["outcome"], "complete")
        review = self.seen[-1]
        self.assertNotIn("tools", review)
        payload = json.loads(review["messages"][-1]["content"])
        self.assertEqual(payload["recentWorkingMemory"], [{"request": "Case-819", "answer": "Noted"}])
        self.assertNotIn("Deleted-441", json.dumps(review))
        self.assertNotIn("dropped-tool-observation", json.dumps(review))
        self.assertEqual(payload["actionCount"], 2)
        self.assertEqual(payload["recentObservations"][0], {
            "tool":"bash","ordinal":1,"status":"returned","observationRemoved":True})
        self.assertEqual(len(self.snapshot()["history"]), 3)

    def test_long_review_preserves_first_and_last_evidence(self):
        self.action("work",work="persistent")
        for n in range(1,26):
            self.replies.append(tool(call("bash", {"script":f"echo marker-{n:02}"}, f"call-{n}")))
        self.replies.extend([text("Checked."), verdict("complete")])
        self.send("Check all 25 records. Verify the first and last.")
        entry=self.wait()
        self.assertEqual(entry["stats"]["outcome"],"complete")
        data=json.loads(self.seen[-1]["messages"][-1]["content"])
        self.assertEqual(data["actionCount"],25)
        self.assertEqual([o["ordinal"] for o in data["recentObservations"]],list(range(1,26)))
        self.assertIn("marker-01",data["recentObservations"][0]["result"])
        self.assertIn("marker-25",data["recentObservations"][-1]["result"])

    def test_progress_keeps_user_steps_but_never_revives_removed_results(self):
        marker = secrets.token_hex(16)
        (self.project/"check-1").write_text("echo " + marker + " >&2\nexit 2\n")
        purge = """printf '%s' '{"items":[]}' > "$KEA_CONTEXT" """
        self.replies.extend([
            tool(call("bash",{"script":"bash check-1"},"first")),
            tool(call("bash",{"script":purge},"drop")),
            text("One step."), verdict("blocked"),
            text("Checked."), verdict("complete")
        ])
        self.action("work",work="persistent")
        task=self.send("Run bash check-1, then bash check-12 and verify both.")
        entry=self.wait()
        self.assertEqual(entry["stats"]["outcome"], "blocked")
        check=json.loads(self.seen[3]["messages"][-1]["content"])
        self.assertNotIn(marker,json.dumps(check))
        self.assertEqual(check["recentObservations"][0], {
            "tool":"bash", "ordinal":1, "status":"failed", "observationRemoved":True,
            "requestedAction":"bash check-1"})
        self.assertIn(marker,json.dumps(entry["events"]))
        self.close(self.process)
        self.start()
        self.action("resume",id=secrets.token_hex(16),access=self.access,**{"from":task})
        self.assertEqual(self.wait()["stats"]["outcome"], "complete")
        self.assertNotIn(marker,json.dumps(self.seen[4:]))
        self.assertIn("observationRemoved",json.dumps(self.seen[4]))

    def test_progress_review_separate_from_effort_and_resume_after_restart(self):
        self.action("work", work="persistent")
        self.action("effort", effort="high")
        self.action("access", access="full")
        self.replies.extend([text("Started."), verdict("continue", "Verify the file."),
            tool(call("bash", {"script": "printf once >> proof"})), text("Saved."), verdict("blocked"),
            text("Resumed safely."), verdict("complete")])
        task = self.send("Create a file once and verify it.")
        entry = self.wait()
        self.assertEqual(entry["stats"]["outcome"], "blocked")
        self.assertEqual([e["decision"] for e in entry["events"] if e["kind"] == "checkpoint"],
                         ["continue", "blocked"])
        self.assertTrue(all(req.get("reasoning_effort") == "high" for req in self.seen))
        self.close(self.process)
        self.start()
        self.assertEqual(self.snapshot()["access"], "sandbox")
        resume = dict(id=secrets.token_hex(16), access=self.access, **{"from": task})
        self.action("resume", **resume)
        self.action("resume", **resume)
        last = self.wait()
        self.assertEqual(last["stats"]["outcome"], "complete")
        self.assertEqual(last["resumes"], task)
        self.assertEqual(last["work"], "persistent")
        self.assertEqual((self.project / "proof").read_text(), "once")
        self.assertEqual(len(self.seen), 7)
        self.assertIn("Prior checkpoint", json.dumps(self.seen[5]))
        self.assertIn("proof", json.dumps(self.seen[5]))

    def test_crash_separates_the_original_journal_from_the_selected_working_set(self):
        arrived, release = threading.Event(), threading.Event()
        removed = secrets.token_hex(12)
        retained = secrets.token_hex(12)
        stale = secrets.token_hex(12)
        (self.project/"old").write_text(f"echo {removed} >&2\nexit 101\n")
        (self.project/"current").write_text(f"echo {retained}\n")
        def hold():
            arrived.set()
            release.wait(12)
            return text("Too late.")

        self.replies.append(text("Previous exchange "+stale))
        self.send("Previous question")
        self.wait()
        self.action("work", work="persistent")
        clear = """printf '%s' '{"items":[{"text":"Retained instruction"}]}' > "$KEA_CONTEXT" """
        self.replies.extend([tool(call("bash", {"script":"bash old"}, "old")),
            tool(call("bash", {"script":clear}, "edit")),
            tool(call("bash", {"script":"bash current"}, "new"),
                 call("bash", {"script":"echo second"}, "second", 1)),
            hold, text("Recovered."), verdict("complete")])
        task=self.send("Run bash old, clean working memory, then run bash current.")
        try:
            self.assertTrue(arrived.wait(10))
            self.process.kill()
            self.assertNotIn(self.key, "".join(self.process.communicate(timeout=8)))
        finally:
            release.set()
        self.start()
        interrupted=self.request("read/demo/original")["history"][-1]
        self.assertEqual(interrupted["status"], "interrupted")
        self.assertEqual(sum(e["kind"]=="result" for e in interrupted["events"]),4)
        self.assertIn(removed, json.dumps(interrupted["events"]))
        self.assertNotIn(removed, json.dumps(interrupted["progress"]))
        self.assertNotIn("_resume", interrupted)
        self.action("resume",id=secrets.token_hex(16),access=self.access,**{"from":task})
        self.assertEqual(self.wait()["stats"]["outcome"], "complete")
        self.assertEqual(len(self.seen),7)
        for secret in (removed, stale):
            self.assertNotIn(secret, json.dumps(self.seen[5:]))
        self.assertIn("Retained instruction",json.dumps(self.seen[5:]))
        self.assertIn(retained,json.dumps(self.seen[5]))
        messages=self.seen[5]["messages"]
        calls=[c for m in messages if (c := m.get("tool_calls"))]
        self.assertEqual([[c["id"] for c in batch] for batch in calls],[["edit"],["new","second"]])
        review=json.loads(self.seen[6]["messages"][-1]["content"])
        self.assertEqual(review["actionCount"],4)
        self.assertTrue(review["recentObservations"][0]["observationRemoved"])
        self.assertIn(retained,json.dumps(review))
        self.assertEqual(self.request("read/demo/original")["history"][-2], interrupted)

    def test_killed_service_cannot_replay_a_completed_write_or_inherit_full_access(self):
        arrived, release = threading.Event(), threading.Event()

        def in_flight():
            arrived.set()
            release.wait(12)
            return text("Stale response after interruption.")

        self.action("work", work="persistent")
        self.action("access", access="full")
        self.replies.extend([tool(call("bash", {"script": "printf once >> receipt"})), in_flight,
                             text("Checked the saved result."), verdict("complete")])
        task = self.send("Write to receipt once. Verify the result.")
        try:
            self.assertTrue(arrived.wait(8))
            self.assertEqual((self.project / "receipt").read_text(), "once")
            self.process.kill()
            log = "".join(self.process.communicate(timeout=8))
            self.assertNotIn(self.key, log)
        finally:
            release.set()
        self.start()
        snapshot = self.snapshot()
        self.assertEqual(snapshot["access"], "sandbox")
        self.assertIsNone(snapshot["active"])
        self.assertEqual(snapshot["history"][-1]["status"], "interrupted")
        self.assertEqual(len(self.seen), 2)
        self.action("resume", id=secrets.token_hex(16), access=self.access, **{"from": task})
        resumed = self.wait()
        self.assertEqual(resumed["stats"]["outcome"], "complete")
        self.assertEqual(resumed["resumes"], task)
        self.assertNotIn("Stale response", json.dumps(self.seen[2]))
        self.assertIn("Prior checkpoint", json.dumps(self.seen[2]))
        self.assertIn("printf once", json.dumps(self.seen[2]))
        self.assertEqual((self.project / "receipt").read_text(), "once")
        self.assertEqual(len(self.seen), 4)

    def test_manual_retry_duplicate_sends_and_refresh_dont_repeat_side_effects(self):
        self.action("access", access="full")
        self.replies.extend([tool(call("bash", {"script":"printf once >> proof"})),
                             [packet({"content":"Half reply"})], 502, text("Complete.")])
        ident = self.send()
        self.action("send", text="Check this request.", id=ident, access=self.access)
        self.action("send", text="Altered request", id=ident, access=self.access, rejected=True)
        def retry(number):
            entry = self.wait(lambda s: any(e.get("attempt")==number for e in s["history"][-1]["events"]))
            return next(e["ticket"] for e in entry["events"] if e.get("attempt")==number)
        first = retry(1)
        self.assertIn("Half reply", json.dumps(self.snapshot()))
        self.action("retry", id=ident, ticket=first)
        second = retry(2)
        self.assertNotEqual(second, first)
        self.action("retry", id=ident, ticket=first, rejected=True)
        self.action("retry", id=ident, ticket=second)
        entry = self.wait()
        self.assertEqual(entry["answer"], "Complete.")
        self.assertEqual((self.project / "proof").read_text(), "once")
        self.assertEqual(len(self.seen),4)
        self.assertEqual(self.seen[1], self.seen[3])
        self.assertEqual(len(self.snapshot()["history"]), 1)

    def test_stop_during_retry_after_does_not_replay_or_accept_early_retry(self):
        self.action("work", work="persistent")
        self.replies.extend([(429,{},{"Retry-After":"3"}), text("New work.")])
        ident=self.send()
        entry=self.wait(lambda s: any("retryAt" in e for e in s["history"][-1]["events"]))
        retry = next(e for e in entry["events"] if "retryAt" in e)
        self.assertNotIn("ticket",retry)
        self.assertGreaterEqual(retry["seconds"],3)
        self.action("stop",id=ident)
        self.assertEqual(self.wait()["status"], "failed")
        self.action("work",work="standard")
        self.send("Separate request")
        self.assertEqual(self.wait()["answer"],"New work.")
        time.sleep(3)
        self.assertEqual(len(self.seen),2)

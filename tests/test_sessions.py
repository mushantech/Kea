"""Exercise the model-facing session operations across isolated CLI launches."""
import json
import unittest
import test_cli as cli


class Sessions(unittest.TestCase):
    setUp = cli.LocalAgent.setUp
    configure = cli.LocalAgent.configure
    cli = cli.LocalAgent.cli

    def test_context_is_the_persisted_prefix_across_processes(self):
        script = """printf '%s' '{"items":[{"text":"保存这一条笔记"}]}' > "$KEA_CONTEXT" """
        replies = [cli.text("first"), cli.tool(cli.call("bash", {"script": script})),
                   cli.text("second"), cli.text("third")]
        with cli.gateway(self.key, replies) as (url, seen):
            self.configure(url)
            self.cli("--offline", "run", "Do not repeat this marker")
            self.cli("--offline", "run", "Keep a short note")
            saved = self.cli("context")[0]
            transcript = self.cli("history")[0]
            self.cli("--offline", "run", "Next")
        self.assertEqual(saved["items"][0], {"kind": "note", "text": "保存这一条笔记"})
        self.assertEqual(saved["messages"], seen[3]["messages"][1:-1])
        self.assertNotIn("Do not repeat this marker", json.dumps(saved))
        self.assertEqual(transcript["history"][0]["request"], "Do not repeat this marker")
        self.assertEqual(saved["sources"], [None, transcript["path"][-1]])
        self.assertNotIn("_memory", json.dumps(transcript))

    def test_model_manages_profile_sessions_without_gaining_file_privileges(self):
        replies = [cli.text("first"), cli.text("second")]
        with cli.gateway(self.key, replies) as (url, seen):
            self.configure(url)
            self.cli("-s", "source", "--offline", "run", "Original")
            self.cli("-s", "source", "--offline", "run", "Later")
            saved = self.cli("-s", "source", "history")[0]
            first = saved["path"][0]

            def operation(action, **kwargs):
                replies.extend([cli.tool(cli.call("sessions", {"action": action, **kwargs})),
                                cli.text("processed")])
                events = self.cli("--offline", "run", "Manage the requested conversation")
                outputs = [e["output"] for e in events if e["kind"] == "result"]
                self.assertEqual(len(outputs), 1)
                self.assertNotIn(self.key, json.dumps(outputs))
                return outputs[0]

            self.assertEqual(operation("list")["current"], "default")
            self.assertEqual(operation("history", session="source", offset=1)["history"][0]["request"], "Later")
            self.assertEqual(operation("context", session="source")["items"][0]["request"], "Original")
            branch = operation("fork", session="source", at=first)["id"]
            self.assertEqual(self.cli("-s", branch, "context")[0]["sources"], [first])
            self.assertTrue(operation("archive", session=branch)["archived"])
            self.assertFalse(operation("restore", session=branch)["archived"])
            self.assertEqual(operation("rename", session=branch, title="分支")["title"], "分支")
            self.assertEqual(self.cli("-s", "source", "history")[0], saved)
            self.assertIn("error", operation("history", session="../config.json"))
            for payload in ({"action":"create","path":str(self.work)},
                            {"action":"delete","session":"source"},
                            {"action":"rename","title":"x","access":"full"}):
                replies.append(cli.tool(cli.call("sessions", payload)))
                self.cli("--offline", "run", "Reject an invalid operation", ok=False)
            self.assertNotIn("computer", [t["function"]["name"] for t in seen[-1]["tools"]])
            self.assertEqual(self.cli("-s", "source", "history")[0], saved)

    def test_native_messages_keep_context_notes_and_session_actions_separate(self):
        def action(name, data, ident):
            return cli.native_frames({"type": "tool_use", "name": name, "id": ident, "input": {}},
                                     "tool_use", json.dumps(data))
        script = """printf '%s' '{"items":[{"text":"only the note"}]}' > "$KEA_CONTEXT" """
        replies = [cli.native_frames({"type":"text","text":"before"}),
                   action("bash", {"script":script}, "clear"),
                   action("sessions", {"action":"context"}, "check"),
                   cli.native_frames({"type":"text","text":"ready"})]
        with cli.gateway(self.key, replies, "messages") as (url, seen):
            self.configure(url, "messages")
            self.cli("--offline", "run", "Removed text")
            events = self.cli("--offline", "run", "Keep the note")
        self.assertNotIn("Removed text", json.dumps(seen[-1]))
        calls = [e for e in events if e["kind"] == "result" and e["name"] == "sessions"]
        self.assertEqual(calls[0]["output"]["items"][0]["text"], "only the note")
        self.assertEqual(self.cli("context")[0]["items"][0]["text"], "only the note")

    def test_custom_ui_survives_repeated_launch_and_has_a_working_session_bridge(self):
        self.cli("ui")
        start = self.home / "ui"
        self.assertIn("sessions", (start/"bridge.js").read_text())
        for asset in (cli.ROOT / "src" / "ui").iterdir():
            if asset.is_file() and not asset.name.startswith("."):
                self.assertEqual((start / asset.name).read_bytes(), asset.read_bytes(), asset.name)
        custom = ["chat.js", "index.html", "API.md", "bridge.js", "turns.css", "editors.css", "fork.js"]
        for name in custom:
            (start / name).write_text("Personal change")
        self.cli("ui")
        self.cli("ui")
        for name in custom:
            self.assertEqual((start / name).read_text(), "Personal change")

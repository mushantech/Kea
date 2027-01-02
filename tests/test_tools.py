"""Project/global tools, including arbitrary source not known to Kea."""
import json
import subprocess
import sys
import unittest
import test_cli as cli


class ToolScopes(unittest.TestCase):
    setUp = cli.LocalAgent.setUp
    configure = cli.LocalAgent.configure
    cli = cli.LocalAgent.cli

    def test_tools_persist_by_canonical_project_and_global_scope(self):
        project = """set -eu
test "$KEA_TOOLS" = "$KEA_PROJECT_TOOLS"
printf '%s\\n' 'fn main() { println!("project-only"); }' > "$KEA_SCRATCH/tool.rs"
rustc --edition=2021 "$KEA_SCRATCH/tool.rs" -o "$KEA_TOOLS/bin/local-counter"
local-counter"""
        shared = """set -eu
test "$KEA_TOOLS" = "$KEA_GLOBAL_TOOLS"
printf '%s\\n' '#!/bin/bash' 'echo across-projects' > "$KEA_TOOLS/bin/example-helper"
chmod 700 "$KEA_TOOLS/bin/example-helper"
example-helper"""
        other = self.parent / "other"
        other.mkdir()
        replies = [cli.tool(cli.call("install_tool", {"scope": "project", "script": project}),
                            cli.call("install_tool", {"scope": "global", "script": shared}, "call-2", 1)),
                   cli.text("installed"),
                   cli.tool(cli.call("bash", {"script": "set -e; local-counter; example-helper"})),
                   cli.text("verified"),
                   cli.tool(cli.call("bash", {"script": "if command -v local-counter; then exit 1; fi; example-helper"})),
                   cli.text("isolated")]
        with cli.gateway(self.key, replies) as (url, seen):
            self.configure(url)
            def run(folder, name):
                events = self.cli("--offline", "-w", folder, "-s", name, "run", "Check tools")
                return [e["output"]["stdout"].strip() if e["ok"] else e["output"]["stderr"] for e in events if e["kind"]=="result"]
            self.assertEqual(run(self.work,"build"),["project-only","across-projects"])
            self.assertEqual(run(self.work,"another"),["project-only\nacross-projects"])
            self.assertEqual(run(other,"different"),["across-projects"])
            tools = {t["function"]["name"]:t["function"] for t in seen[0]["tools"]}
            self.assertNotIn("computer",tools)
            self.assertNotIn("name", tools["install_tool"]["parameters"]["properties"])
            self.assertIn("KEA_GLOBAL_TOOLS",json.dumps(seen[0]))
            self.assertEqual(list(self.work.iterdir()), [])

    @unittest.skipUnless(sys.platform == "darwin", "Apple developer tools")
    def test_apple_python_and_linked_project_command_respect_sandbox(self):
        probe = subprocess.run(["/usr/bin/xcrun","--find","python3"], capture_output=True)
        if probe.returncode:
            self.skipTest("No Apple Python installed")
        outside = self.parent / "private.txt"
        outside.write_text("private fixture")
        script = """set -eu
printf '%s\\n' '#!/bin/bash' 'echo local-script' > "$KEA_PROJECT_TOOLS/bin/tool-v1"
chmod 700 "$KEA_PROJECT_TOOLS/bin/tool-v1"
ln -s tool-v1 "$KEA_PROJECT_TOOLS/bin/my-command"
my-command
python3 -c 'import json,sqlite3; print(json.loads("[42]")[0])'
ln -s ../private.txt test-link
if cat test-link 2>/dev/null; then exit 13; fi
rm test-link
"""
        with cli.gateway(self.key, [cli.tool(cli.call("bash", {"script":script})),cli.text("ok")]) as (url, _):
            self.configure(url)
            records = self.cli("--offline","-w",self.work,"run","Check tools")
            event = next(e for e in records if e["kind"]=="result")
            self.assertTrue(event["ok"],event["output"]["stderr"])
            self.assertEqual(event["output"]["stdout"], "local-script\n42\n")

    def test_trusted_rust_tool_can_query_model_without_key_or_parent_context(self):
        rust = r"""set -eu
test -z "${TEST_AGENT_SECRET:-}"
cat > "$KEA_SCRATCH/prompt.rs" <<'RUST'
use std::io::Write;
use std::process::{Command,Stdio};
fn main(){
    let mut q = Command::new("kea-model")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    q.stdin.take().unwrap().write_all("independent task".as_bytes()).unwrap();
    let output = q.wait_with_output().unwrap();
    assert!(output.status.success());
    println!("observed {}",String::from_utf8(output.stdout).unwrap());
}
RUST
rustc "$KEA_SCRATCH/prompt.rs" -o "$KEA_TOOLS/bin/example-review"
example-review"""
        check = 'if command -v kea-model; then exit 1; fi; echo closed'
        replies = [cli.tool(cli.call("bash", {"script": rust, "model": True})),
                   cli.text("child response"),cli.tool(cli.call("bash", {"script": check},"check")),
                   cli.text("parent response")]
        with cli.gateway(self.key, replies) as (url, seen):
            self.configure(url, key_mode="--key-env")
            events = self.cli("--offline", "--effort", "high", "run", "Private parent conversation")
        results = [e for e in events if e["kind"]=="result"]
        self.assertTrue(results[0]["ok"], results[0]["output"])
        self.assertEqual(results[0]["output"]["stdout"].strip(),"observed child response")
        self.assertEqual(results[1]["output"]["stdout"].strip(),"closed")
        self.assertEqual(sum(e["kind"]=="inference" for e in events),1)
        self.assertEqual("".join(e["text"] for e in events if e["kind"]=="text"),"parent response")
        self.assertEqual(seen[1]["messages"],[{"role":"user","content":"independent task"}])
        self.assertNotIn("tools",seen[1])
        self.assertEqual(seen[1]["reasoning_effort"],"high")
        self.assertEqual(seen[1]["model"],"fixture")

    def test_messages_pipe_is_text_only_and_does_not_dispatch_child_tools(self):
        script = "printf 'quick check' | kea-model"
        begin = cli.native_frames({"type":"tool_use","name":"bash","id":"outer","input":{}},
                                  "tool_use",json.dumps({"script":script,"model":True}))
        unexpected = cli.native_frames({"type":"tool_use","name":"bash","id":"child","input":{}},
                                       "tool_use",json.dumps({"script":"touch unexpected"}))
        end = cli.native_frames({"type":"text","text":"Handled tool error"})
        with cli.gateway(self.key,[begin,unexpected,end],"messages") as (url,seen):
            self.configure(url,"messages")
            events=self.cli("--offline","-w",self.work,"run","Work")
        self.assertFalse((self.work/"unexpected").exists())
        self.assertEqual(len(seen),3)
        self.assertNotIn("tools",seen[1])
        self.assertNotIn("system",seen[1])
        self.assertEqual(seen[1]["max_tokens"],128000)
        self.assertEqual([e["ok"] for e in events if e["kind"]=="result"],[False])

    def test_local_npm_packages_can_be_installed_and_reused(self):
        build = r"""set -eu
if ! command -v npm >/dev/null; then echo 'npm unavailable'; exit 0; fi
mkdir -p "$KEA_SCRATCH/pkg"
cd "$KEA_SCRATCH/pkg"
printf '%s' '{"name":"unlisted-test-kit","version":"1.0.0","bin":{"new-check":"main.js"}}' > package.json
printf '%s\n' '#!/usr/bin/env node' 'console.log("kit installed")' > main.js
tar -czf "$KEA_SCRATCH/pkg.tgz" -C "$KEA_SCRATCH" pkg
npm install -g --offline --ignore-scripts "$KEA_SCRATCH/pkg.tgz" >/dev/null
new-check"""
        replies = [cli.tool(cli.call("install_tool",{"script":build,"scope":"global"})),
                   cli.text("done"),cli.tool(cli.call("bash",{"script":"new-check"})),cli.text("tested")]
        with cli.gateway(self.key,replies) as (url,_):
            self.configure(url)
            for i in range(2):
                events=self.cli("--offline","-s","npm"+str(i),"run","test npm")
                result=next(e for e in events if e["kind"]=="result")
                if result["output"]["stdout"].strip()=="npm unavailable":
                    self.skipTest("Install optional npm runtime to exercise npm packages")
                self.assertTrue(result["ok"],result["output"])
                self.assertEqual(result["output"]["stdout"].strip(),"kit installed")

    def test_large_project_scratch_and_install_files_survive(self):
        # Real writes, not sparse files. A large temporary archive must not
        # make a later command fail after a successful installation.
        build = """set -eu
printf '%20971520s' x > payload
test "$(wc -c <payload)" -eq 20971520
cat payload payload payload payload payload payload payload > "$KEA_SCRATCH/archive"
test "$(wc -c <"$KEA_SCRATCH/archive")" -eq 146800640
cp payload "$KEA_TOOLS/tool-data"
wc -c <"$KEA_TOOLS/tool-data" """
        use = """set -eu
cmp payload "$KEA_PROJECT_TOOLS/tool-data"
wc -c <"$KEA_PROJECT_TOOLS/tool-data" """
        replies = [cli.tool(cli.call("install_tool", {"script": build})),
                   cli.tool(cli.call("bash", {"script": use}, "use")), cli.text("done")]
        with cli.gateway(self.key, replies) as (url, _):
            self.configure(url)
            events = self.cli("--offline", "-w", self.work, "run", "Check large files")
        results = [e for e in events if e["kind"] == "result"]
        self.assertEqual(len(results), 2)
        for e in results:
            self.assertTrue(e["ok"], e["output"])
            self.assertEqual(int(e["output"]["stdout"]), 20971520)
        self.assertEqual((self.work / "payload").stat().st_size, 20971520)

    def test_verbose_commands_keep_writing_files_and_return_a_bounded_preview(self):
        script = "set -eu; printf '%1048576s' x > output; cat output; cat output >&2; echo done > receipt"
        with cli.gateway(self.key,[cli.tool(cli.call("bash",{"script":script})),cli.text("ok")]) as (url, _):
            self.configure(url)
            events=self.cli("--offline","-w",self.work,"run","test command output")
        result=next(e for e in events if e["kind"]=="result")
        self.assertTrue(result["ok"])
        self.assertTrue(result["output"]["truncated"])
        self.assertEqual(len(result["output"]["stdout"]),32768)
        self.assertEqual(len(result["output"]["stderr"]),32768)
        self.assertEqual((self.work/"output").stat().st_size,1048576)
        self.assertEqual((self.work/"receipt").read_text().strip(),"done")

    def test_personal_git_ui_is_editable_and_can_be_previewed_offline(self):
        script = """set -eu
cd "$KEA_UI"
test -s API.md
test ! -r ../config.json
git rev-parse --verify HEAD
printf '%s' '<!doctype html><title>Custom UI</title><main>Personal layout</main>' > index.html
git add index.html
git commit -qm "Change UI"
git rev-list --count HEAD"""
        replies=[cli.tool(cli.call("bash",{"script":script})),
                 cli.tool(cli.call("browser",{"path":"$KEA_UI/index.html","screenshot":False,"actions":[{"action":"expect","value":"Personal layout"}]},"b")),
                 cli.text("verified")]
        with cli.gateway(self.key,replies) as (url,seen):
            self.configure(url)
            events=self.cli("--offline","run","Change the local interface")
            results=[e for e in events if e["kind"]=="result"]
            self.assertTrue(results[0]["ok"],results[0]["output"].get("stderr"))
            self.assertTrue(results[0]["output"]["stdout"].strip().endswith("2"))
            if any(t["function"]["name"]=="browser" for t in seen[0]["tools"]):
                self.assertTrue(results[-1]["ok"],results[-1]["output"].get("error"))
                self.assertEqual(results[-1]["output"]["completed"],1)
            self.assertIn("Personal layout",(self.home/"ui/index.html").read_text())
            self.assertEqual(self.cli("ui")[0]["directory"],str((self.home/"ui").resolve()))

if __name__ == "__main__":
    unittest.main()

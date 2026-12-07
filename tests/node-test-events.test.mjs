// The node tests of make test leave every event of their run in a file, so a run that ends before the human reporter prints its
// failures still names their cause (S318).
import test from "node:test";
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { lines, windows } from "./platform.mjs";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const reporter = path.join(root, "scripts", "node-test-events.mjs");

/** Runs node --test on `files` with the human reporter and the event reporter, and resolves to the events of the run. */
function runWithEvents(t, folder, files) {
  const events = path.join(folder, "events.jsonl");
  // node --test marks its child processes with NODE_TEST_CONTEXT, and a run that inherits it runs no file of its own.
  const env = { ...process.env };
  delete env.NODE_TEST_CONTEXT;
  return new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [
      // node loads a reporter as a module, whose name is a URL; a path of Windows with its drive letter is not one (S329-5).
      "--test", "--test-reporter=spec", "--test-reporter-destination=stdout",
      `--test-reporter=${pathToFileURL(reporter).href}`, `--test-reporter-destination=${events}`, ...files,
    ], { cwd: folder, env, stdio: ["ignore", "pipe", "pipe"], signal: t.signal });
    const output = [];
    child.stdout.on("data", (chunk) => output.push(chunk));
    child.stderr.on("data", (chunk) => output.push(chunk));
    child.on("error", (error) => {
      if (error.name !== "AbortError") reject(error);
    });
    child.on("close", (status) => {
      let lines = [];
      try {
        lines = readFileSync(events, "utf8").split("\n").filter(Boolean).map((line) => JSON.parse(line));
      } catch (error) {
        reject(new Error(`the run wrote no events (status ${status}): ${error.message}\n${Buffer.concat(output)}`));
        return;
      }
      resolve(lines);
    });
  });
}

test("a test file that a signal ends leaves the signal and its last output in the events (S318)", { timeout: 30000 }, async (t) => {
  const folder = realpathSync(mkdtempSync(path.join(tmpdir(), "node-test-events-")));
  t.after(() => rmSync(folder, { recursive: true, force: true }));
  writeFileSync(path.join(folder, "ended.mjs"), [
    'import test from "node:test";',
    'test("first", () => {});',
    // The kill follows the write of the output, which a pipe takes later on some systems.
    'test("ended", () => { process.stderr.write("the last output\\n", () => process.kill(process.pid, "SIGTERM")); return new Promise((resolve) => setTimeout(resolve, 5000)); });',
    'test("after", () => {});',
    "",
  ].join("\n"));
  const events = await runWithEvents(t, folder, ["ended.mjs"]);
  const file = path.join(folder, "ended.mjs");
  const output = events.find((event) => event.type === "test:stderr" && event.file === file);
  assert.equal(output?.message, "the last output\n", JSON.stringify(events));
  const failed = events.find((event) => event.type === "test:fail" && event.file === file && event.nesting === 0);
  // The end of the file as scripts/node-test-events.mjs states it: the signal on macOS and Linux, and on Windows, which has no
  // signals, the exit status 1 of TerminateProcess with no signal.
  const end = windows ? { exitCode: 1, signal: null } : { exitCode: null, signal: "SIGTERM" };
  assert.deepEqual({ exitCode: failed?.error?.exitCode, signal: failed?.error?.signal }, end, JSON.stringify(events));
  assert.ok(events.indexOf(output) < events.indexOf(failed), "the output comes before the end of the file");
  assert.ok(events.every((event) => typeof event.at === "string"), "every event has its time");
});

test("a failed test leaves its error with its cause in the events (S318)", { timeout: 30000 }, async (t) => {
  const folder = realpathSync(mkdtempSync(path.join(tmpdir(), "node-test-events-")));
  t.after(() => rmSync(folder, { recursive: true, force: true }));
  writeFileSync(path.join(folder, "failed.mjs"), [
    'import test from "node:test";',
    'import assert from "node:assert/strict";',
    'test("passed", () => {});',
    'test("failed", () => { assert.equal(1, 2, "one is not two"); });',
    "",
  ].join("\n"));
  const events = await runWithEvents(t, folder, ["failed.mjs"]);
  const passed = events.find((event) => event.type === "test:pass" && event.name === "passed");
  const failed = events.find((event) => event.type === "test:fail" && event.name === "failed");
  assert.ok(passed, JSON.stringify(events));
  // node adds the compared values after the message of the assertion.
  assert.match(failed?.error?.cause?.message ?? "", /^one is not two\b/, JSON.stringify(events));
  assert.equal(typeof failed?.duration_ms, "number");
});

test("make test writes the events of its node tests into a file of the test runs folder (S318)", { timeout: 30000 }, () => {
  const env = { ...process.env };
  delete env.MAKEFLAGS;
  delete env.CARGO_TARGET_DIR;
  const result = spawnSync("make", ["-n", "--no-print-directory", "test"], { cwd: root, encoding: "utf8", timeout: 25000, env });
  assert.equal(result.status, 0, result.stderr);
  // make for Windows ends its lines with \r\n.
  const line = lines(result.stdout).split("\n").find((command) => /node --test\b.* tests\/$/.test(command));
  assert.ok(line, `make test runs no node test of tests/: ${result.stdout}`);
  assert.match(line, /--test-reporter=spec --test-reporter-destination=stdout/);
  assert.match(line, /--test-reporter=\.\/scripts\/node-test-events\.mjs --test-reporter-destination=target\/test-runs\/node-events-\S+\.jsonl/);
});

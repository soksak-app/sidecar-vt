// The Rust test runner prints a running line before the result of each test (S76-1). nextest prints no start line in its
// human output, so the runner prints the started events of nextest's libtest JSON output.
import test from "node:test";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { formatEvent } from "../scripts/nextest-run.mjs";
import { lines as unixLines, nodeProgram, withPathFirst } from "./platform.mjs";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const runner = path.join(root, "scripts", "nextest-run.mjs");
const name = "soksak-sidecar-vt-core::serve_events$request_operation_names_the_kind_of_request";

/**
 * Runs the runner with `args` and reads its output as it comes, so an output of any size passes: the result holds the status
 * or the signal that ended the runner and every byte of both streams. The end of the test, at its time limit too, ends the runner.
 */
function runRunner(t, args, env = process.env) {
  const started = Date.now();
  return new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [runner, ...args], { cwd: root, env, stdio: ["ignore", "pipe", "pipe"], signal: t.signal });
    const stdout = [];
    const stderr = [];
    child.stdout.on("data", (chunk) => stdout.push(chunk));
    child.stderr.on("data", (chunk) => stderr.push(chunk));
    child.on("error", (error) => {
      if (error.name !== "AbortError") reject(error);
    });
    child.on("close", (status, signal) => {
      resolve({
        status,
        signal,
        elapsed_ms: Date.now() - started,
        stdout: Buffer.concat(stdout).toString("utf8"),
        stderr: Buffer.concat(stderr).toString("utf8"),
      });
    });
  });
}

/**
 * Writes both streams of a run of the runner whole, and its status, signal, time and sizes, into a new folder of
 * target/test-runs named after `label`, and returns the folder: the message of a failure cuts the output, the folder keeps it.
 */
function keepOutput(result, label) {
  const folder = path.join(root, "target", "test-runs", `nextest-run-${label}-${Date.now()}-${process.pid}`);
  mkdirSync(folder, { recursive: true });
  writeFileSync(path.join(folder, "stdout.txt"), result.stdout);
  writeFileSync(path.join(folder, "stderr.txt"), result.stderr);
  writeFileSync(path.join(folder, "result.json"), `${JSON.stringify({
    status: result.status,
    signal: result.signal,
    elapsed_ms: result.elapsed_ms,
    stdout_bytes: Buffer.byteLength(result.stdout),
    stderr_bytes: Buffer.byteLength(result.stderr),
  })}\n`);
  return folder;
}

test("a started event prints a running line and a passed event prints its elapsed time (S76-1)", { timeout: 30000 }, () => {
  assert.equal(formatEvent(JSON.stringify({ type: "test", event: "started", name })), "RUNNING soksak-sidecar-vt-core::serve_events request_operation_names_the_kind_of_request");
  assert.equal(
    formatEvent(JSON.stringify({ type: "test", event: "ok", name, exec_time: 0.01486175 })),
    "PASS [   0.015s] soksak-sidecar-vt-core::serve_events request_operation_names_the_kind_of_request",
  );
});

test("the runner prints the running line of a test before its pass line (S76-1)", { timeout: 240000 }, async (t) => {
  const result = await runRunner(t, ["--config-file", ".config/nextest.toml", "-p", "soksak-sidecar-vt-core", "-E", "test(=request_operation_names_the_kind_of_request)"]);
  if (result.status !== 0) {
    const kept = keepOutput(result, "running-line");
    assert.fail(`runner exited with ${result.status}, signal ${result.signal}, after ${result.elapsed_ms} ms, ${result.stdout.length} bytes of output and ${result.stderr.length} of errors, kept in ${kept}: ${result.stderr.slice(-4000)}`);
  }
  const lines = unixLines(result.stdout).split("\n");
  const running = lines.findIndex((line) => line === "RUNNING soksak-sidecar-vt-core::serve_events request_operation_names_the_kind_of_request");
  const passed = lines.findIndex((line) => /^PASS \[ *[0-9.]+s\] soksak-sidecar-vt-core::serve_events request_operation_names_the_kind_of_request$/.test(line));
  assert.notEqual(running, -1, "no running line for the test");
  assert.notEqual(passed, -1, "no pass line for the test");
  assert.ok(running < passed, "the running line comes after the pass line");
});

// The runner reads the output of Cargo through the link check of scripts/check-link.mjs (S163). A cargo first on PATH prints
// one linker line of rustc on its standard error and succeeds.
for (const [line, status] of [
  ["warning: ld: warning: object file (/tmp/frame.o) was built for newer 'macOS' version (27.0) than being linked (14.4)", 1],
  ["warning: ld: warning: ignoring duplicate libraries: '-lc'", 0],
]) {
  test(`the runner ends with status ${status} when Cargo prints ${JSON.stringify(line)} (S163)`, { timeout: 15000 }, async (t) => {
    const folder = mkdtempSync(path.join(tmpdir(), "nextest-run-link-"));
    t.after(() => rmSync(folder, { recursive: true, force: true }));
    const cargo = nodeProgram(folder, "cargo", `await write(process.stderr, ${JSON.stringify(`${line}\n`)});\nprocess.exit(0);`);
    const result = await runRunner(t, ["--workspace"], withPathFirst({ ...process.env, ...cargo.env }, [folder]));
    assert.equal(result.status, status, `signal ${result.signal}: ${result.stdout}\n${result.stderr}`);
    assert.ok(result.stderr.includes(line), result.stderr);
  });
}

// The output of a run has no size limit: a build that rebuilds the workspace, or that links thousands of objects that the link
// check names, prints megabytes, and the runner passes every line of it and ends with the status of Cargo (S316).
test("the runner passes an output of any size and ends with the status of Cargo (S316)", { timeout: 30000 }, async (t) => {
  const folder = mkdtempSync(path.join(tmpdir(), "nextest-run-size-"));
  t.after(() => rmSync(folder, { recursive: true, force: true }));
  // 40000 lines of 60 characters on each stream: 2.4 MB each, more than any fixed buffer of a reader of the runner.
  const cargo = nodeProgram(folder, "cargo", [
    "let text = \"\";",
    "for (let i = 1; i <= 40000; i++) text += `${String(i).padStart(59, \"0\")}\\n`;",
    "await Promise.all([write(process.stdout, text), write(process.stderr, `${text}last line\\n`)]);",
    "process.exit(0);",
  ].join("\n"));
  const result = await runRunner(t, ["--workspace"], withPathFirst({ ...process.env, ...cargo.env }, [folder]));
  assert.equal(result.status, 0, `runner exited with ${result.status}, signal ${result.signal}`);
  assert.equal(result.stdout.split("\n").filter(Boolean).length, 40000);
  assert.ok(result.stderr.endsWith("last line\n"), result.stderr.slice(-200));
});

// A failed run of the runner leaves both of its streams whole in a folder of target/test-runs, whose path the failure names, so
// the cause of a failure that the message of the test cuts stays readable after the run (S318).
test("a failed run of the runner leaves its whole output in the test runs folder (S318)", { timeout: 30000 }, async (t) => {
  const folder = mkdtempSync(path.join(tmpdir(), "nextest-run-kept-"));
  t.after(() => rmSync(folder, { recursive: true, force: true }));
  const cargo = nodeProgram(folder, "cargo", [
    "let out = \"\";",
    "let err = \"\";",
    "for (let i = 1; i <= 20000; i++) {",
    "  out += `out ${String(i).padStart(55, \"0\")}\\n`;",
    "  err += `err ${String(i).padStart(55, \"0\")}\\n`;",
    "}",
    "await Promise.all([write(process.stdout, out), write(process.stderr, err)]);",
    "process.exit(3);",
  ].join("\n"));
  const result = await runRunner(t, ["--workspace"], withPathFirst({ ...process.env, ...cargo.env }, [folder]));
  assert.equal(result.status, 3);
  const kept = keepOutput(result, "kept-output-test");
  t.after(() => rmSync(kept, { recursive: true, force: true }));
  assert.ok(kept.startsWith(path.join(root, "target", "test-runs")), kept);
  assert.equal(readFileSync(path.join(kept, "stdout.txt"), "utf8"), result.stdout);
  assert.equal(readFileSync(path.join(kept, "stderr.txt"), "utf8"), result.stderr);
  assert.deepEqual(JSON.parse(readFileSync(path.join(kept, "result.json"), "utf8")),
    { status: 3, signal: null, elapsed_ms: result.elapsed_ms, stdout_bytes: Buffer.byteLength(result.stdout), stderr_bytes: Buffer.byteLength(result.stderr) });
});


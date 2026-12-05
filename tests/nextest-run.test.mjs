// The Rust test runner prints a running line before the result of each test (S76-1). nextest prints no start line in its
// human output, so the runner prints the started events of nextest's libtest JSON output.
import test from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { formatEvent } from "../scripts/nextest-run.mjs";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const runner = path.join(root, "scripts", "nextest-run.mjs");
const name = "soksak-sidecar-vt-core::serve_events$request_operation_names_the_kind_of_request";

test("a started event prints a running line and a passed event prints its elapsed time (S76-1)", { timeout: 30000 }, () => {
  assert.equal(formatEvent(JSON.stringify({ type: "test", event: "started", name })), "RUNNING soksak-sidecar-vt-core::serve_events request_operation_names_the_kind_of_request");
  assert.equal(
    formatEvent(JSON.stringify({ type: "test", event: "ok", name, exec_time: 0.01486175 })),
    "PASS [   0.015s] soksak-sidecar-vt-core::serve_events request_operation_names_the_kind_of_request",
  );
});

test("the runner prints the running line of a test before its pass line (S76-1)", { timeout: 240000 }, () => {
  const result = spawnSync(
    process.execPath,
    [runner, "--config-file", ".config/nextest.toml", "-p", "soksak-sidecar-vt-core", "-E", "test(=request_operation_names_the_kind_of_request)"],
    { cwd: root, encoding: "utf8", timeout: 230000 },
  );
  assert.equal(result.status, 0, `runner exited with ${result.status}, signal ${result.signal}, error ${result.error?.code}, ${result.stdout.length} bytes of output and ${result.stderr.length} of errors: ${result.stderr.slice(-4000)}`);
  const lines = result.stdout.split("\n");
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
  test(`the runner ends with status ${status} when Cargo prints ${JSON.stringify(line)} (S163)`, { timeout: 15000 }, (t) => {
    const folder = mkdtempSync(path.join(tmpdir(), "nextest-run-link-"));
    t.after(() => rmSync(folder, { recursive: true, force: true }));
    const cargo = path.join(folder, "cargo");
    writeFileSync(cargo, `#!/bin/sh\nprintf '%s\\n' ${JSON.stringify(line)} >&2\nexit 0\n`);
    chmodSync(cargo, 0o755);
    const result = spawnSync(process.execPath, [runner, "--workspace"], {
      cwd: root,
      encoding: "utf8",
      timeout: 10000,
      env: { ...process.env, PATH: `${folder}:${process.env.PATH}` },
    });
    assert.equal(result.status, status, `${result.stdout}\n${result.stderr}`);
    assert.ok(result.stderr.includes(line), result.stderr);
  });
}

// The output of a run has no size limit: a build that rebuilds the workspace, or that links thousands of objects that the link
// check names, prints megabytes, and the runner passes every line of it and ends with the status of Cargo (S316).
test("the runner passes an output of any size and ends with the status of Cargo (S316)", { timeout: 30000 }, (t) => {
  const folder = mkdtempSync(path.join(tmpdir(), "nextest-run-size-"));
  t.after(() => rmSync(folder, { recursive: true, force: true }));
  const cargo = path.join(folder, "cargo");
  // 40000 lines of 60 characters on each stream: 2.4 MB each, more than any fixed buffer of a reader of the runner.
  writeFileSync(cargo, [
    "#!/bin/sh",
    `awk 'BEGIN { for (i = 1; i <= 40000; i++) { printf "%059d\\n", i; printf "%059d\\n", i > "/dev/stderr" } }'`,
    "printf 'last line\\n' >&2",
    "exit 0",
    "",
  ].join("\n"));
  chmodSync(cargo, 0o755);
  const result = spawnSync(process.execPath, [runner, "--workspace"], {
    cwd: root,
    encoding: "utf8",
    timeout: 25000,
    env: { ...process.env, PATH: `${folder}:${process.env.PATH}` },
  });
  assert.equal(result.status, 0, `runner exited with ${result.status}, signal ${result.signal}, error ${result.error?.code}`);
  assert.equal(result.stdout.split("\n").filter(Boolean).length, 40000);
  assert.ok(result.stderr.endsWith("last line\n"), result.stderr.slice(-200));
});


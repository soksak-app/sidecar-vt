// make check-range checks the commit messages and the checklist history of a range, and no git hook runs at a push (S325).
import test from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import path from "node:path";
import { HOME_VARIABLE, lines, makeProgram, nodeProgram, root, shellFolders, systemEnvironment, windows, withoutSh } from "./platform.mjs";

// Cargo names an executable <name>.exe for a Windows target, and make build copies it under the same name (S329-5).
const EXE = windows ? "\\.exe" : "";

// Prints the recipe of a target without running it; the recipe lines name every command the target runs.
// MAKEFLAGS and RANGE may come from an outer make, so they are removed.
// A make run inside another make prints its directory, so the recipe is printed without it. make for Windows ends its lines
// with \r\n, which the recipe reads as \n.
function recipe(target, variables = []) {
  const env = { ...process.env };
  delete env.MAKEFLAGS;
  delete env.RANGE;
  delete env.CARGO_TARGET_DIR;
  const result = spawnSync("make", ["-n", "--no-print-directory", ...variables, target], { cwd: root, encoding: "utf8", timeout: 30000, env });
  assert.equal(result.status, 0, `make -n ${target} failed: ${result.stderr}`);
  return lines(result.stdout);
}

// A published commit is kept, so CI checks the message and the checklist history of each commit since the previous release tag
// (core docs/spec/installation.md#release-checks); make test runs the format check.
test("make check-range runs the commit message check and the checklist history check of RANGE (S154, S325)", { timeout: 30000 }, () => {
  const commands = recipe("check-range", ["RANGE=v0.0.1..HEAD"]).trim().split("\n");
  assert.deepEqual(commands, [
    'pnpm exec sok-check commits "v0.0.1..HEAD"',
    'pnpm exec sok-check docs --range "v0.0.1..HEAD"',
  ]);
});

test("make check-range without RANGE names its usage and fails (S325)", { timeout: 30000 }, () => {
  const env = { ...process.env };
  delete env.MAKEFLAGS;
  delete env.RANGE;
  const result = spawnSync("make", ["-s", "--no-print-directory", "check-range"], { cwd: root, encoding: "utf8", timeout: 25000, env });
  assert.equal(result.status, 2, result.stderr);
  assert.match(result.stderr, /^make check-range RANGE=<revision range>\n/);
});

test("make build and release pass an explicit diagnostics feature to Cargo (S78)", { timeout: 30000 }, () => {
  const build = recipe("build", ["FEATURES=diagnostics"]);
  const release = recipe("release", ["FEATURES=diagnostics", "OUT=/tmp/vt-s78-dry-run"]);
  assert.match(build, /cargo(?:\.exe)? build\s+--features diagnostics\s+-p soksak-sidecar-vt-alacritty/);
  assert.match(release, /cargo(?:\.exe)? build\s+--features diagnostics\s+-p soksak-sidecar-vt-alacritty/);
  assert.match(release, /^node scripts\/pack\.mjs "\/tmp\/vt-s78-dry-run" "(?:darwin|linux|windows)-(?:arm64|x64)"$/m);
});

// Cargo writes the executables where CARGO_TARGET_DIR names, so the copy reads the same folder (S159). The copy runs through
// scripts/files.mjs, because cmd.exe has no cp (S331).
test("make build copies the executables from the target directory of Cargo (S159)", { timeout: 30000 }, () => {
  const named = recipe("build", ["CARGO_TARGET_DIR=/tmp/sidecar-vt-S159-dry-run"]);
  assert.match(named, new RegExp(`^node scripts/files\\.mjs copy /tmp/sidecar-vt-S159-dry-run/debug/sok-vt-alacritty${EXE} vt-alacritty/build/sok-vt-alacritty${EXE}$`, "m"));
  assert.match(named, new RegExp(`^node scripts/files\\.mjs copy /tmp/sidecar-vt-S159-dry-run/debug/sok-vt-replay${EXE} vt-alacritty/build/sok-vt-replay${EXE}$`, "m"));
  const unnamed = recipe("build");
  assert.match(unnamed, new RegExp(`^node scripts/files\\.mjs copy target/debug/sok-vt-alacritty${EXE} vt-alacritty/build/sok-vt-alacritty${EXE}$`, "m"));
  assert.match(unnamed, new RegExp(`^node scripts/files\\.mjs copy target/debug/sok-vt-replay${EXE} vt-alacritty/build/sok-vt-replay${EXE}$`, "m"));
});

test("no git hook runs at a push (S325)", { timeout: 30000 }, () => {
  assert.equal(existsSync(path.join(root, ".githooks", "pre-push")), false, "a pre-push hook runs checks at a push");
});

// Each Rust test reports its own result, elapsed time and time limit through cargo-nextest with the declared config (S76).
test("make test runs each Rust test through cargo-nextest with the declared config (S76)", { timeout: 30000 }, () => {
  const commands = recipe("test");
  // make for Windows names cargo by its Windows path, which ends with .exe (S329-5).
  const harnessLines = commands.split("\n").filter((line) => /cargo(?:\.exe)? test\b/.test(line));
  assert.deepEqual(harnessLines.filter((line) => !/--doc\b/.test(line)), [], "make test runs a Rust test through the default harness");
  assert.match(commands, /node scripts\/nextest-run\.mjs --config-file \.config\/nextest\.toml[^\n]*--workspace/);
  const config = readFileSync(path.join(root, ".config", "nextest.toml"), "utf8");
  assert.match(config, /terminate-after\s*=/, "the nextest config declares no per-test termination limit");
});

// cargo-nextest does not run doc tests, and the doc-test output of cargo has no per-test time or limit, so make test runs no
// doc test: the usage examples of the Rust sources are unit tests that run through cargo-nextest (S76-2).
test("make test runs no doc test, so every Rust test has a nextest time and limit (S76-2)", { timeout: 30000 }, () => {
  const commands = recipe("test");
  assert.deepEqual(commands.split("\n").filter((line) => /cargo(?:\.exe)? test\b.*--doc\b/.test(line)), [], "make test runs a doc test");
});

// The installation stage is make install (core docs/spec/plugins.md#repositories); the build and the tests consume what it installed.
test("make install installs the locked dependencies, and no other target installs (F275-vt-sidecar)", { timeout: 30000 }, () => {
  assert.deepEqual(recipe("install").trim().split("\n"), ["pnpm install --frozen-lockfile"]);
  const makefile = readFileSync(path.join(root, "Makefile"), "utf8");
  assert.deepEqual(makefile.split("\n").filter((line) => /^[^\t#][^:=]*:(?!=).*\bnode_modules\b/.test(line)), [], "a target depends on node_modules");
});

// cc compiles the Objective-C frame of the core for MACOSX_DEPLOYMENT_TARGET and rustc links for it. Without it cc compiles
// for the version of the SDK and rustc links for its own default, so every command that runs Cargo, and the tests that
// start Cargo, give it MACOS_MINIMUM, the one value of the Makefile (S163).
// cmd.exe takes no variable before a command, and the value concerns macOS alone, so on Windows no command sets one (S331).
test("each command of build, test and repeat that runs Cargo gives it MACOS_MINIMUM (S163)", { timeout: 30000 }, () => {
  const definitions = readFileSync(path.join(root, "Makefile"), "utf8").split("\n").filter((line) => /^MACOS_MINIMUM\s*=/.test(line));
  assert.equal(definitions.length, 1, "the Makefile must define MACOS_MINIMUM once");
  const minimum = definitions[0].replace(/^MACOS_MINIMUM\s*=\s*/, "").trim();
  assert.match(minimum, /^\d+\.\d+$/, `MACOS_MINIMUM is ${JSON.stringify(minimum)}`);
  const target = new RegExp(`(?:^|\\s)MACOSX_DEPLOYMENT_TARGET=${minimum.replace(".", "\\.")}\\s`);
  const recipes = [recipe("build"), recipe("test"), recipe("repeat", ["PACKAGE=soksak-sidecar-vt-core", "COUNT=1"])];
  const commands = recipes.flatMap((lines) => lines.split("\n")).filter((line) => /\bcargo(?:\.exe)? (?:build|clippy|test)\b|nextest-run\.mjs|node --test\b.* tests\/$/.test(line));
  assert.ok(commands.some((line) => /node --test\b.* tests\/$/.test(line)), "make test runs no node test");
  for (const command of commands) {
    if (windows) {
      assert.doesNotMatch(command, /^\S+=/, `the command sets a variable, which cmd.exe does not take: ${command}`);
    } else {
      assert.match(command, target, `the command gives Cargo no MACOSX_DEPLOYMENT_TARGET=${minimum}: ${command}`);
    }
  }
});

// rustc reports a linked object that was built for a newer macOS than the link under the lint linker_info, which is
// allowed by default, so the link prints nothing. Every member of the workspace warns on it, so rustc prints the line that
// scripts/check-link.mjs reads (S163).
test("every member of the workspace prints linker_info (S163)", { timeout: 30000 }, () => {
  const workspace = readFileSync(path.join(root, "Cargo.toml"), "utf8");
  const lints = workspace.match(/^\[workspace\.lints\.rust\]\n((?:[^[\n].*\n?)*)/m);
  assert.ok(lints, "Cargo.toml declares no [workspace.lints.rust]");
  assert.match(lints[1], /^linker_info = "warn"$/m, "the workspace does not warn on linker_info");
  const members = JSON.parse(workspace.match(/^members = (\[.*\])$/m)[1]);
  assert.notEqual(members.length, 0);
  for (const member of members) {
    const manifest = readFileSync(path.join(root, member, "Cargo.toml"), "utf8");
    assert.match(manifest, /^\[lints\]\nworkspace = true$/m, `${member}/Cargo.toml does not take the lints of the workspace`);
  }
});

// rustup installs cargo in $CARGO_HOME/bin, which is ~/.cargo/bin when CARGO_HOME is unset (S165), and adds that folder to
// PATH in the shell profile, which the shell of make does not read. GNU Make 3.81 runs a recipe line without shell
// characters itself and looks its program up in its own PATH, not in the PATH that the Makefile exports, so the Makefile
// resolves cargo once into CARGO and every recipe runs $(CARGO) (S164).
const cargoHome = process.env.CARGO_HOME || path.join(homedir(), ".cargo");

// Runs the line `$(CARGO) --version`, which holds no shell character, as a probe target after the Makefile.
function cargoVersion(env) {
  return spawnSync(makeProgram(), ["-s", "--no-print-directory", "-f", "Makefile", "-f", "-", "run-cargo"], {
    cwd: root,
    input: "run-cargo:\n\t$(CARGO) --version\n",
    encoding: "utf8",
    timeout: 25000,
    env,
  });
}

test("a recipe line that make runs without a shell runs the cargo of CARGO_HOME without it on PATH (S165)", { timeout: 30000 }, () => {
  const bin = path.join(cargoHome, "bin");
  const PATH = process.env.PATH.split(path.delimiter).filter((folder) => path.resolve(folder) !== path.resolve(bin)).join(path.delimiter);
  const env = { ...systemEnvironment(), [HOME_VARIABLE]: homedir(), PATH };
  for (const name of ["CARGO_HOME", "RUSTUP_HOME"]) if (process.env[name]) env[name] = process.env[name];
  const result = cargoVersion(env);
  assert.equal(result.status, 0, `make runs no cargo: ${result.stdout}${result.stderr}`);
  assert.match(result.stdout, /^cargo \d+\.\d+\.\d+/);
});

test("make runs the cargo in the bin folder of the CARGO_HOME that the environment names (S165)", { timeout: 30000 }, (t) => {
  const folder = mkdtempSync(path.join(tmpdir(), "cargo-home-"));
  t.after(() => rmSync(folder, { recursive: true, force: true }));
  mkdirSync(path.join(folder, "cargo-home", "bin"), { recursive: true });
  // On Windows the program is a copy of node, which answers --version with its own version.
  const printed = windows ? process.version : "cargo 0.0.0 of CARGO_HOME";
  nodeProgram(path.join(folder, "cargo-home", "bin"), "cargo", `await write(process.stdout, ${JSON.stringify(`${printed}\n`)});\nprocess.exit(0);`);
  const result = cargoVersion({
    ...systemEnvironment(),
    [HOME_VARIABLE]: folder,
    CARGO_HOME: path.join(folder, "cargo-home"),
    PATH: shellFolders().join(path.delimiter),
  });
  assert.equal(result.status, 0, `make runs no cargo: ${result.stdout}${result.stderr}`);
  assert.equal(lines(result.stdout), `${printed}\n`);
});

test("every recipe line runs cargo through $(CARGO) (S164)", { timeout: 5000 }, () => {
  const lines = readFileSync(path.join(root, "Makefile"), "utf8").split("\n").filter((line) => line.startsWith("\t"));
  // A quoted string is an argument, such as a message that names cargo, so it is left out.
  const bare = lines.filter((line) => /(?:^|[\s;|&(])cargo(?=\s|$)/.test(line.replaceAll("$(CARGO)", "").replace(/"[^"]*"/g, '""')));
  assert.deepEqual(bare, [], "a recipe line runs cargo by name");
});

// A target that runs cargo stops with a message when no cargo was found, and the targets that run no cargo do not need one.
test("build, test and repeat check that cargo was found, and the check names the folder of rustup (S164)", { timeout: 30000 }, () => {
  for (const [target, variables] of [["build", []], ["test", []], ["repeat", ["PACKAGE=soksak-sidecar-vt-core", "COUNT=1"]]]) {
    assert.match(recipe(target, variables), /^node -e "if \(process\.argv\[1\] === ''\) .*" ".*cargo(?:\.exe)?" "make: cargo is on neither PATH nor /m,
      `make ${target} does not check that cargo was found`);
  }
  const home = windows ? "C:/nonexistent" : "/nonexistent";
  // The PATH keeps node, which the check runs, and must hold no cargo, or the check would find one.
  const found = shellFolders().filter((folder) => existsSync(path.join(folder, windows ? "cargo.exe" : "cargo")));
  assert.deepEqual(found, [], "a folder of the PATH of the test holds cargo");
  const result = spawnSync(makeProgram(), ["-s", "--no-print-directory", "check-cargo"], {
    cwd: root,
    encoding: "utf8",
    timeout: 25000,
    env: { ...systemEnvironment(), [HOME_VARIABLE]: home, PATH: shellFolders().join(path.delimiter) },
  });
  assert.notEqual(result.status, 0, result.stderr);
  assert.match(result.stderr, new RegExp(`cargo is on neither PATH nor ${home}/\\.cargo/bin`));
});

// Each command that links runs under the link check: Cargo through scripts/check-link.mjs, and cargo-nextest through
// scripts/nextest-run.mjs, which reads the output of Cargo with the same check (S163).
test("each Cargo command of build, test and repeat runs under the link check (S163)", { timeout: 30000 }, () => {
  const recipes = [recipe("build"), recipe("test"), recipe("repeat", ["PACKAGE=soksak-sidecar-vt-core", "COUNT=1"])];
  const commands = recipes.flatMap((lines) => lines.split("\n")).filter((line) => /\bcargo(?:\.exe)? (?:build|clippy|test|nextest)\b|nextest-run\.mjs/.test(line));
  assert.notEqual(commands.length, 0);
  for (const command of commands) {
    assert.match(command, /\bnode scripts\/check-link\.mjs \S*\bcargo(?:\.exe)? (?:build|clippy|test)\b|\bnode scripts\/nextest-run\.mjs\b/, `the command runs Cargo outside the link check: ${command}`);
  }
});

// A test that measures the allocations of its process, as the tests of engine_flood_test.rs do, requires that no other test
// runs in that process. make test runs each test in its own process through cargo-nextest, so make repeat runs the tests
// through the same runner instead of cargo test, which runs the tests of one binary in threads of one process (S200).
test("make repeat runs each test in its own process through the runner of make test (S200)", { timeout: 30000 }, () => {
  const lines = recipe("repeat", ["PACKAGE=soksak-sidecar-vt-alacritty", "COUNT=1", "TEST=a_flood_of_line_feeds_reports_no_lost_rows"]).split("\n");
  assert.ok(!lines.some((line) => /\bcargo(?:\.exe)? test\b/.test(line)), `make repeat runs cargo test:\n${lines.join("\n")}`);
  const runs = lines.filter((line) => /\bnode scripts\/nextest-run\.mjs --config-file \.config\/nextest\.toml\b/.test(line));
  assert.equal(runs.length, 1, `make repeat runs no cargo-nextest run:\n${lines.join("\n")}`);
  assert.match(runs[0], / -p soksak-sidecar-vt-alacritty /);
  assert.match(runs[0], / -E "test\(=a_flood_of_line_feeds_reports_no_lost_rows\)"/);
});

// The recipes run with cmd.exe as well as with sh, because GNU Make for Windows runs them with sh only when it finds sh on PATH
// and an ordinary Windows has none: the Makefile names no shell, and with no sh on PATH make reads its values and runs the
// checks of make test (S331).
test("the Makefile names no shell, and its recipes hold no syntax of a POSIX shell outside the targets of macOS (S331)", { timeout: 5000 }, () => {
  const makefile = readFileSync(path.join(root, "Makefile"), "utf8");
  assert.doesNotMatch(makefile, /^\s*SHELL\s*[:?]?=/m, "the Makefile must not name a shell");
  const macos = new Set(["release-candidate", "measure-program-redraw", "check-process-identity"]);
  let target = "";
  const posix = [];
  for (const line of makefile.split("\n")) {
    const rule = line.match(/^([A-Za-z][\w-]*):(?!=)/);
    if (rule) target = rule[1];
    if (!line.startsWith("\t") || macos.has(target)) continue;
    if (/\$\$|\|\||&&|\btest -[nz]\b|\bmkdir -p\b|^\t@?cp |'/.test(line.replace(/"[^"]*"/g, '""'))) posix.push(`${target}: ${line.trim()}`);
  }
  assert.deepEqual(posix, [], "a recipe needs a POSIX shell");
});

test("with no sh on PATH, make reads its values and runs the checks of make test on Windows (S331)", {
  skip: !windows,
  timeout: 300000,
}, () => {
  const env = withoutSh();
  delete env.MAKEFLAGS;
  delete env.CARGO_TARGET_DIR;
  const values = spawnSync(makeProgram(), ["-s", "--no-print-directory", "--eval", "print-values: ; @echo [$(PLATFORM)] [$(TEST_RUN_STAMP)]", "print-values"],
    { cwd: root, encoding: "utf8", timeout: 30000, env });
  assert.equal(values.status, 0, values.stderr);
  assert.match(lines(values.stdout).trim(), /^\[windows-(?:x64|arm64)\] \[\d{8}T\d{6}-\d+\]$/);
  const checks = lines(spawnSync(makeProgram(), ["-n", "--no-print-directory", "test"], { cwd: root, encoding: "utf8", timeout: 30000, env }).stdout)
    .trim().split("\n").filter((line) => /\bsok-check\b|scripts\/files\.mjs mkdir \S*test-runs$/.test(line));
  assert.equal(checks.length, 4, `make test runs the checks ${JSON.stringify(checks)}`);
  checks.forEach((line, index) => {
    const result = spawnSync(makeProgram(), ["-s", "--no-print-directory", "--eval", `probe-${index}: ; ${line}`, `probe-${index}`],
      { cwd: root, encoding: "utf8", timeout: 120000, env });
    assert.equal(result.status, 0, `${line}\n${result.stdout}${result.stderr}`);
  });
});

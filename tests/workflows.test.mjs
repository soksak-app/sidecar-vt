// Checks the workflows against core docs/spec/plugins.md: a person starts the release (gh workflow run release.yml --ref main)
// and ci.yml runs only when the release calls it or a person starts it
// (core docs/spec/installation.md#release-checks); the release runs ci.yml and the release
// gate, and writes the npm pack file of the built sidecar folder without a core release; no workflow checks out another
// repository, the dependencies on core are the packed release files of the core release that package.json pins, and the
// workflows install the Rust toolchain that rust-toolchain.toml declares.
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { spawnSync } from "node:child_process";
import test from "node:test";
import { lines } from "./platform.mjs";

const read = (path) => readFileSync(new URL(`../${path}`, import.meta.url), "utf8");
const release = read(".github/workflows/release.yml");

test("a person starts the release, ci.yml runs only when the release calls it or a person starts it, and the release runs ci.yml and the release gate (S325)", { timeout: 1000 }, () => {
  assert.match(release, /^on:\n {2}workflow_dispatch:\n(?! )/m, "release.yml must start only on workflow_dispatch");
  assert.doesNotMatch(release, /^ {2}push:/m, "release.yml must not start on a push");
  assert.doesNotMatch(release, /^\s*tags:/m, "release.yml must not start on a pushed tag");
  assert.match(release, /^\s*uses: \.\/\.github\/workflows\/ci\.yml$/m, "release.yml must run ci.yml as its checks");
  const ci = read(".github/workflows/ci.yml");
  assert.match(ci, /^on:\n {2}workflow_call:\n {2}workflow_dispatch:\n(?! )/m, "ci.yml must start only when release.yml calls it or a person starts it");
  assert.doesNotMatch(ci, /github\.event/, "no step of ci.yml may depend on the event that started it");
  assert.match(ci, /^ +run: make check-range RANGE="\$\(git describe --tags --abbrev=0\)\.\.HEAD"$/m, "ci.yml must check the commits since the previous release tag");
  assert.match(release, /sok-check release vt-alacritty\/package\.json docs\/features\.md/, "release.yml must run the release gate");
  assert.match(release, /git ls-remote origin refs\/heads\/main/, "the release must require the run commit to be the head of main");
  assert.match(release, /git ls-remote --tags origin "refs\/tags\/v\$VERSION"/, "the release must require the tag to be absent");
});

test("the release writes the npm pack file of the sidecar and downloads no core release", { timeout: 1000 }, () => {
  assert.match(release, /^\s*run: make release .*OUT=dist$/m, "release.yml must run make release with OUT=dist");
  for (const [pattern, what] of [[/gh release download/, "a release download"], [/CORE_RELEASE/, "a core release variable"],
    [/SOK=/, "a sok path"]]) {
    assert.doesNotMatch(release, pattern, `release.yml must not hold ${what}`);
  }
});

test("make release writes the npm pack file of vt-alacritty named with the platform into the folder that OUT names", { timeout: 30000 }, () => {
  // A make that runs inside another make, as `make test` runs this test, prints its directory around the commands unless it is
  // told not to.
  const result = spawnSync("make", ["--no-print-directory", "-n", "release", "OUT=/releases"], { cwd: new URL("..", import.meta.url), encoding: "utf8", timeout: 25000 });
  assert.equal(result.status, 0, result.stderr);
  // The pack runs in scripts/pack.mjs, so the recipe holds no syntax of a POSIX shell and runs with cmd.exe as well as with sh
  // (S331).
  const pack = lines(result.stdout).trim().split("\n").at(-1);
  assert.match(pack, /^node scripts\/pack\.mjs "\/releases" "(?:darwin|linux|windows)-(?:arm64|x64)"$/, `make release runs ${JSON.stringify(pack)}`);
  const script = read("scripts/pack.mjs");
  assert.match(script, /"pack", "--silent", "--pack-destination", out, "\.\/vt-alacritty"/, "scripts/pack.mjs must run npm pack of vt-alacritty into the folder");
  assert.match(script, /-\$\{platform\}\.tgz/, "scripts/pack.mjs must name the release with the platform");
  assert.doesNotMatch(read("Makefile"), /\bSOK\b|sidecar release/, "the Makefile must not name a sok");
});

test("the checks and the release run on the runner of each release platform", { timeout: 1000 }, () => {
  const ci = read(".github/workflows/ci.yml");
  for (const [file, text] of [["ci.yml", ci], ["release.yml", release]]) {
    assert.match(text, /^ {8}os: \[macos-15, ubuntu-24\.04, windows-latest\]$/m, `${file} must run on darwin-arm64, linux-x64 and windows-x64 runners`);
    // The Windows runner installs GNU make, which runs the recipes with cmd.exe when no sh is on PATH (S331), and the steps of
    // Windows run in its default shell and not in the bash of Git for Windows, whose MSYS runtime changes the token of the
    // processes that it starts (S332-7). A checkout of Windows writes the line ends of Windows, which the checks and the tests
    // read as other text, so the checkout keeps the line ends of the repository (S329-5).
    assert.doesNotMatch(text, /^\s*shell: bash$/m, `${file} must run the steps of Windows without the bash of Git for Windows`);
    assert.match(text, /if: runner\.os == 'Windows'\n {8}run: git config --global core\.autocrlf false\n {6}- uses: actions\/checkout@v4/,
      `${file} must check out the line ends of the repository on Windows`);
    assert.match(text, /if: runner\.os == 'Windows'\n {8}run: choco install make --no-progress -y/, `${file} must install GNU make on Windows`);
    assert.match(text, /if: runner\.os == 'Linux'\n {8}run: sudo apt-get update && sudo apt-get install -y libcairo2-dev libpango1\.0-dev libgdk-pixbuf-2\.0-dev libfontconfig-dev/,
      `${file} must install the libraries of the Linux frame renderer`);
  }
  assert.match(release, /files: dist\/\*\n {10}fail_on_unmatched_files: true/, "the release must publish the file of each platform under one tag");
});

// Each executable path of sidecar.json names the program without the extension of Windows, and the release of windows-x64
// holds the file with .exe (core docs/spec/sidecars.md#executable-file), so the files of the package list both (S329-5).
test("the package packs the file of each declared executable on every platform", { timeout: 1000 }, () => {
  const manifest = JSON.parse(read("vt-alacritty/sidecar.json"));
  const files = JSON.parse(read("vt-alacritty/package.json")).files;
  for (const executable of [manifest.executable, manifest.replay.executable]) {
    assert.doesNotMatch(executable, /\.exe$/i, `sidecar.json names ${executable} with the extension .exe, which Windows adds`);
    for (const file of [executable, `${executable}.exe`]) assert.ok(files.includes(file), `package.json files ${JSON.stringify(files)} lack ${file}`);
  }
});

test("no workflow checks out another repository", { timeout: 1000 }, () => {
  for (const file of readdirSync(new URL("../.github/workflows/", import.meta.url)).filter((name) => name.endsWith(".yml"))) {
    assert.doesNotMatch(read(`.github/workflows/${file}`), /^\s*repository:/m, `${file} checks out another repository`);
  }
});

test("the checks come from the kit releases, and no check takes a command or the plugin API of core", { timeout: 1000 }, () => {
  const manifest = JSON.parse(read("package.json"));
  assert.equal(manifest.devDependencies["@soksak/plugin-api"], undefined);
  for (const file of ["Makefile", ...readdirSync(new URL("../tests/", import.meta.url)).filter((name) => name.endsWith(".mjs")).map((name) => `tests/${name}`)]) {
    assert.doesNotMatch(read(file), /\bSOKSAK_EVENTS\b|(?:\bfrom\s+|\bimport\s*\(\s*)["']@soksak\/plugin-api/, `${file} takes a command or the plugin API of core`);
  }
});

test("the native process identity is the packed release file of the core release that package.json pins", { timeout: 1000 }, () => {
  const manifest = JSON.parse(read("package.json"));
  const base = "https://github.com/soksak-app/core/releases/download/v0.0.25";
  assert.equal(manifest.optionalDependencies["@soksak/native-process-identity-darwin"],
    `${base}/soksak-native-process-identity-darwin-0.0.25.tgz`);
});


test("pnpm-workspace.yaml names no git source of core", { timeout: 1000 }, () => {
  assert.doesNotMatch(read("pnpm-workspace.yaml"), /github\.com\/soksak-app\/core\.git/,
    "the dependencies on core are packed release files, so no setting names a git source of core");
});

test("the workflows install the Rust toolchain that rust-toolchain.toml declares", { timeout: 1000 }, () => {
  const declared = read("rust-toolchain.toml");
  const channel = declared.match(/^channel\s*=\s*"([^"]+)"$/m)?.[1];
  assert.match(channel ?? "", /^\d+\.\d+\.\d+$/, "rust-toolchain.toml declares no exact Rust version");
  const components = JSON.parse(declared.match(/^components\s*=\s*(\[.*\])$/m)?.[1] ?? "null");
  assert.deepEqual(components?.sort(), ["clippy", "rustfmt"], "rust-toolchain.toml declares other components than clippy and rustfmt");
  for (const name of ["ci.yml", "release.yml"]) {
    const workflow = read(`.github/workflows/${name}`);
    const installs = workflow.match(/dtolnay\/rust-toolchain@\S+/g) ?? [];
    assert.equal(installs.length, 1, `${name} must install Rust once`);
    assert.match(installs[0], /@[0-9a-f]{40}$/i, `${name} must use an immutable action revision`);
    const settings = workflow.match(/dtolnay\/rust-toolchain@\S+\n\s+with:\n((?: {10}.+\n)+)/)?.[1] ?? "";
    assert.equal(settings.match(/^\s*toolchain:\s*(\S+)$/m)?.[1], channel, `${name} installs another toolchain than rust-toolchain.toml declares`);
    const installed = settings.match(/^\s*components:\s*(.+)$/m)?.[1] ?? "";
    assert.deepEqual(installed.split(",").map((component) => component.trim()).sort(), components, `${name} installs other components than rust-toolchain.toml declares`);
  }
});

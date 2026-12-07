import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { copyFile, mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import test, { after } from "node:test";

const repository = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const buildScript = await readFile(join(repository, "vt-alacritty/build.rs"));
const cases = [
  {
    name: "a missing sidecar declaration reports its path through the build result",
    declaration: null,
    expected: "sidecar.json: read declaration:",
  },
  {
    name: "invalid sidecar JSON reports its path through the build result",
    declaration: "{",
    expected: "sidecar.json: invalid JSON:",
  },
  {
    name: "a missing display name reports the declaration field through the build result",
    declaration: JSON.stringify({ protocol: 1 }),
    expected: "sidecar.json: displayName must be a non-empty string",
  },
];

// The cases build their crates in one target folder, so the dependencies of the build script are built once. A build has
// no fixed duration: a cold build on Windows took longer than 25 s, so neither the cargo run nor the test has a time limit,
// and cargo ends by itself, with the refusal of the build script that the case judges or with another failure that the
// assertions report (S331).
const shared = await mkdtemp(join(tmpdir(), "vt-build-script-target-"));
after(() => rm(shared, { recursive: true, force: true }));

for (const contractCase of cases) {
  test(contractCase.name, async (t) => {
    const temporary = await mkdtemp(join(tmpdir(), "vt-build-script-contract-"));
    t.after(() => rm(temporary, { recursive: true, force: true }));

    const crate = join(temporary, "crate");
    await mkdir(crate);
    await writeFile(
      join(crate, "Cargo.toml"),
      '[package]\nname = "vt-build-script-contract"\nversion = "0.0.0"\nedition = "2024"\n' +
        '[build-dependencies]\nserde_json = "1"\npkg-config = "0.3"\n',
    );
    await mkdir(join(crate, "src"));
    await copyFile(join(repository, "tests/fixtures/build-script/main.rs"), join(crate, "src/main.rs"));
    await writeFile(join(crate, "build.rs"), buildScript);
    // rustup selects the toolchain of rust-toolchain.toml only inside the repository; the crate of the test lies outside it, so it
    // holds the same file, and cargo there is the declared version instead of the default toolchain of the machine (S329-5).
    await copyFile(join(repository, "rust-toolchain.toml"), join(crate, "rust-toolchain.toml"));
    if (contractCase.declaration !== null) {
      await writeFile(join(crate, "sidecar.json"), contractCase.declaration);
    }

    const result = spawnSync(
      "cargo",
      ["check", "--offline", "--manifest-path", join(crate, "Cargo.toml")],
      {
        cwd: crate,
        encoding: "utf8",
        env: { ...process.env, CARGO_TARGET_DIR: shared },
      },
    );
    assert.equal(result.error, undefined, `${result.error ?? ""}\n${result.stderr}`);
    assert.equal(result.status, 101, `${result.stdout}\n${result.stderr}`);
    assert.match(result.stderr, new RegExp(contractCase.expected));
  });
}

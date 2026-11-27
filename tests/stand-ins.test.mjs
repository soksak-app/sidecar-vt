// The stand-in rule of the tests (core docs/operations/examples.md#test-kinds): a test judges the code only with real inputs. This
// test finds each stand-in of a test source by kind and counts it. A file whose count of a kind differs from its entry in
// tests/stand-ins.json fails, so a new stand-in fails the check; a count below its entry also fails, so the entry is removed with
// the stand-in. An entry names a stand-in that no real input replaces yet and states its held condition in tests/stand-ins.json.
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const SELF = "tests/stand-ins.test.mjs";

// The words that name a stand-in, split at camel-case boundaries and digits, as the core detector splits them.
const STAND_IN_PARTS = new Set(["fake", "fakes", "faked", "faking", "stub", "stubs", "stubbed", "stubbing", "mock", "mocks", "mocked", "mocking"]);
// Global objects whose methods a test may not replace with `t.mock.method`.
const GLOBAL_OBJECTS = "globalThis|global|window|self|document|process|console|Date|performance|Math|JSON|Reflect|Intl|crypto|fetch|structuredClone|setTimeout|setInterval|setImmediate|clearTimeout|clearInterval|queueMicrotask";
const MODULE_REPLACEMENT = /\bmock\.module\b/;
const TIMER_REPLACEMENT = /\bmock\.timers\b|\buseFakeTimers\b|\binstallFakeTimers\b/;
const GLOBAL_REPLACEMENT = new RegExp(String.raw`\bmock\.method\(\s*(?:${GLOBAL_OBJECTS})\b`);
// Shebang text in a string or a template literal, or at the indented start of a line of a multi-line template literal.
const SHEBANG_TEXT = /(?:["'`]|\\[nr])\s*#!\/|^\s+#!\//;
// A file write whose data argument is a literal, which is program text, rather than a value read from a fixture or computed.
const LITERAL_WRITE = /\b(?:writeFileSync|writeFile|WriteFile|fs::write)\(\s*[^,]+,\s*(?:\[\]byte\(\s*|b|r#*)?["'`]/;
// Permission or execution of a file: chmod, a Rust or Go permission call, the process spawn calls, and the 0o7xx or 07xx modes.
const PERMISSION_OR_EXECUTION = /\b(?:chmodSync|chmod|Chmod|set_permissions|spawnSync|execFileSync|execSync|execFile|spawn|Command::new)\b|\bexec\.Command\b|\b0o?7[0-7]{2}\b/;
const PROGRAM_WINDOW = 10;
// A write of the PATH variable, and a value that prepends to it (a delimiter, a concatenation, a join or a shell expansion).
const PATH_WRITE = /\bPATH\s*=(?!=)|\bPATH["']?\s*:(?!:)|\b(?:setenv|Setenv|set_var|putenv)\(\s*["']PATH["']|\b(?:process\.)?env\.PATH\s*=(?!=)/;
const PATH_PREPEND = /\bdelimiter\b|\+|\bjoin\(|\bJoin\(|\$\{?PATH\b/;
// An executable that the test creates in the same file: a mode or a permission call, or a copy of a file that keeps its mode.
const EXECUTABLE_CREATION = /\bchmod\w*|\bChmod\b|\bset_permissions\b|\b0o?7[0-7]{2}\b|\b(?:copyFileSync|copyFile|cpSync|CopyFile)\b|\bfs::copy\b|\bcp\s/;
// A hand-written double of a production trait or of a platform trait: the test implements the trait for its own type, so the
// type answers as the test arranges. The traits are the Engine and SessionPort traits of vt-core and the child traits of portable-pty.
const TRAIT_DOUBLE = /\bimpl\s+(?:[\w]+::)*(?:Engine|SessionPort|Child|ChildKiller)\s+for\s+\w/;
// Records: the documents of docs/ and the changelogs. A record names a stand-in only as an identifier word.
const RECORD_DOCUMENT = /^(?:docs\/.+\.md|CHANGELOG[^/]*\.md)$/;
const SKIPPED_DIRECTORIES = new Set([".git", "node_modules", "target"]);

function isTestSource(file) {
  return /(^|\/)(test|tests|benches)\//.test(file) || /(^|\/)e2e\//.test(file) || /[._]test\.(mjs|js|cjs|ts|go|rs|m|mm)$/.test(file);
}

// Every file of the repository below ROOT, as paths relative to ROOT with forward slashes.
function repositoryFiles(directory = ROOT, prefix = "") {
  return readdirSync(directory, { withFileTypes: true }).flatMap((entry) => {
    if (entry.isDirectory()) {
      return SKIPPED_DIRECTORIES.has(entry.name) ? [] : repositoryFiles(path.join(directory, entry.name), `${prefix}${entry.name}/`);
    }
    return entry.isFile() ? [`${prefix}${entry.name}`] : [];
  });
}

/** The word parts of the identifiers and words of a line, split at digits, camel-case boundaries and every non-letter. */
function standInParts(line) {
  return [...line.matchAll(/[A-Za-z][A-Za-z0-9]*/g)]
    .flatMap(([word]) => word.split(/[0-9]+|(?<=[a-z])(?=[A-Z])|(?<=[A-Z])(?=[A-Z][a-z])/))
    .filter((part) => STAND_IN_PARTS.has(part.toLowerCase()));
}

/** The stand-in findings of one file: a test source gets every kind; a record gets only the identifier kind. */
export function findStandIns(file, text) {
  const lines = text.split("\n");
  const testSource = isTestSource(file);
  const findings = [];
  lines.forEach((line, index) => {
    const kinds = [];
    if (standInParts(line).length) kinds.push("stand-in-name");
    if (testSource) {
      if (MODULE_REPLACEMENT.test(line)) kinds.push("module-replacement");
      if (TIMER_REPLACEMENT.test(line)) kinds.push("timer-replacement");
      if (GLOBAL_REPLACEMENT.test(line)) kinds.push("global-replacement");
      if (SHEBANG_TEXT.test(line) || (LITERAL_WRITE.test(line) &&
        lines.slice(index, index + PROGRAM_WINDOW).some((next) => PERMISSION_OR_EXECUTION.test(next)))) kinds.push("inline-program");
      if (PATH_WRITE.test(line) && PATH_PREPEND.test(line) && EXECUTABLE_CREATION.test(text)) kinds.push("path-tool");
      if (file.endsWith(".rs") && TRAIT_DOUBLE.test(line)) kinds.push("trait-double");
    }
    for (const kind of kinds) findings.push({ file, line: index + 1, kind, text: line.trim() });
  });
  return findings;
}

const KINDS = ["stand-in-name", "module-replacement", "timer-replacement", "global-replacement", "inline-program", "path-tool", "trait-double"];
const allowed = JSON.parse(readFileSync(path.join(ROOT, "tests/stand-ins.json"), "utf8"));
const scanned = repositoryFiles()
  .filter((file) => file !== SELF && (isTestSource(file) || RECORD_DOCUMENT.test(file)))
  .sort();

// The stand-in findings of each scanned file, grouped by file.
function findingsByFile() {
  const grouped = new Map();
  for (const file of scanned) {
    const text = readFileSync(path.join(ROOT, file), "utf8");
    if (text.includes("\0")) continue;
    grouped.set(file, findStandIns(file, text));
  }
  return grouped;
}

test("each test source and record holds no stand-in beyond its entry in tests/stand-ins.json", () => {
  const failures = [];
  const grouped = findingsByFile();
  const files = new Set([...grouped.keys(), ...Object.keys(allowed)]);
  for (const file of [...files].sort()) {
    const list = grouped.get(file) ?? [];
    for (const kind of KINDS) {
      const own = list.filter((finding) => finding.kind === kind);
      const held = allowed[file]?.[kind]?.count ?? 0;
      if (own.length === held) continue;
      failures.push(`${file} ${kind}: ${own.length} found, ${held} held in tests/stand-ins.json`);
      for (const finding of own) failures.push(`${file}:${finding.line} ${kind} ${JSON.stringify(finding.text)}`);
    }
  }
  assert.deepEqual(failures, []);
});

test("each entry of tests/stand-ins.json names a count, the held condition and the item that holds it", () => {
  for (const [file, kinds] of Object.entries(allowed)) {
    for (const [kind, entry] of Object.entries(kinds)) {
      assert.ok(KINDS.includes(kind), `${file} names the unknown kind ${kind}`);
      assert.ok(Number.isInteger(entry.count) && entry.count > 0, `${file} ${kind} has no positive count`);
      assert.match(entry.reason, /\S/, `${file} ${kind} has no reason`);
      assert.match(entry.item, /^S170$/, `${file} ${kind} names no held item`);
    }
  }
});

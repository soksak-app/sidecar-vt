#!/usr/bin/env node
// Checks that every timer of the product sources states why it is a timer (docs/spec/vt-core.md#timers), in the form that core
// F1874 and the terminal plugin P273 hold their timers to. A timer is a wait with a time limit, a sleep or a periodic tick: in Rust
// recv_timeout, wait_timeout*, park_timeout, thread::sleep, the sleep, interval and timeout of tokio::time (also imported by name)
// and SetTimer; in the native sources dispatch_after, a dispatch timer source, NSTimer, a run loop timer, sleep, usleep and
// nanosleep. A loop whose condition reads a clock is a timer too: the condition of a while, and in the native sources the condition
// part of a for; a clock read in the body of a loop or in a comparison outside a loop condition is not. Each timer needs a reason that
// opens a comment on its line or in the comment lines directly above it:
//   timer after <event>: <reason>   the timer gathers or defers the work that follows the named event;
//   timer bound <event>: <reason>   the timer bounds the wait for the named event, which may never come;
//   timer clock <event>: <reason>   the passing of time is itself the input, and the reason names the event that it gives;
//   timer port: <reason>            the function arms the timer of its caller, and each call states its own reason.
// The text after the colon has at least ten characters, and a comment that opens as a reason in another form fails, so a
// malformed reason is never taken for prose. The product sources are the tracked Rust, Objective-C and C files of vt-core/src
// and vt-alacritty/src; in Rust the items under `#[cfg(test)]` are tests and are not read, and string literals and comments are
// not code.
//
//   node scripts/check-timers.mjs
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { Language, Parser } from "web-tree-sitter";

const require = createRequire(import.meta.url);
const root = fileURLToPath(new URL("../", import.meta.url));

/** The folders of the product sources. */
export const PRODUCT_FOLDERS = ["vt-core/src/", "vt-alacritty/src/"];

/** The kinds of the reason of a timer. */
export const KINDS = ["after", "bound", "clock", "port"];

const RUST_TIMERS = [
  /\brecv_timeout\s*\(/,
  /\bwait_timeout\w*\s*\(/,
  /\bpark_timeout\s*\(/,
  /\bthread::sleep\s*\(/,
  /\btime::(sleep|sleep_until|interval|interval_at|timeout|timeout_at)\s*\(/,
  /\bSetTimer\s*\(/,
];

/** The names of the timers of tokio::time and std::thread that a source imports, which it then calls by name. */
const IMPORTED = ["sleep", "sleep_until", "interval", "interval_at", "timeout", "timeout_at"];

/** A reading of a clock in a loop condition. */
const RUST_CLOCK = /\bInstant::now\s*\(|\.elapsed\s*\(|(?<![\w.])now\s*\(/;
const NATIVE_CLOCK = /\b(mach_absolute_time|mach_continuous_time|CACurrentMediaTime|CFAbsoluteTimeGetCurrent|clock_gettime\w*)\s*\(|\[NSDate\s+date\]/;

const NATIVE_TIMERS = [
  /\bdispatch_after\w*\s*\(/,
  /\bdispatch_source_set_timer\b/,
  /\bDISPATCH_SOURCE_TYPE_TIMER\b/,
  /\bNSTimer\b/,
  /\bCFRunLoopTimer\w*/,
  /\b(u|nano)?sleep\s*\(/,
];

/** The reason, which opens a comment: `timer after|bound|clock <event>: <reason>` or `timer port: <reason>`. */
const REASON = /^timer (?:(after|bound|clock) ([^:\s][^:]*)|(port)): (.{10,})$/;
/** A comment that opens as a reason in any other form. */
const MARKER_WORD = /^timer(?:\s+(?:after|bound|clock|port)\b[^:]*)?:/i;

/** The text of a comment without its opening `//`, `///`, `//!`, `/*` or `*`. */
const commentText = (comment) => comment.replace(/^\s*(?:\/\/[\/!]?|\/\*+|\*+)\s?/, "").replace(/\*\/\s*$/, "").trim();

let parser;
async function rustParser() {
  if (parser) return parser;
  await Parser.init();
  parser = new Parser();
  parser.setLanguage(await Language.load(require.resolve("tree-sitter-rust/tree-sitter-rust.wasm")));
  return parser;
}

/**
 * The lines of a Rust source as `{ code, comment }`: `code` is the line with its string and character literals and its
 * comments blanked, empty for a line of an item under `#[cfg(test)]`, and `comment` is the text of the line comments that
 * the line holds.
 */
async function rustLines(text) {
  const tree = (await rustParser()).parse(text);
  if (tree === null) throw new Error("the rust grammar returned no tree");
  try {
    const lines = text.split("\n");
    const code = lines.map((line) => [...line]);
    const comment = lines.map(() => "");
    const blank = (node) => {
      for (let row = node.startPosition.row; row <= node.endPosition.row; row += 1) {
        const from = row === node.startPosition.row ? node.startPosition.column : 0;
        const to = row === node.endPosition.row ? node.endPosition.column : code[row].length;
        for (let column = from; column < to && column < code[row].length; column += 1) code[row][column] = " ";
      }
    };
    const tests = [];
    const loops = new Set();
    const walk = (node) => {
      if (node.type === "attribute_item" && /^#\[\s*cfg\s*\((.*\b)?test\b/.test(node.text)) {
        let item = node.nextNamedSibling;
        while (item && (item.type === "attribute_item" || item.type === "line_comment" || item.type === "block_comment")) {
          item = item.nextNamedSibling;
        }
        if (item) tests.push([item.startPosition.row, item.endPosition.row]);
      }
      if (node.type === "while_expression") {
        const condition = node.childForFieldName("condition");
        if (condition && RUST_CLOCK.test(condition.text)) loops.add(node.startPosition.row);
      }
      if (["line_comment", "block_comment"].includes(node.type)) {
        blank(node);
        if (node.type === "line_comment") comment[node.startPosition.row] += node.text;
        else node.text.split("\n").forEach((text, at) => { comment[node.startPosition.row + at] += text; });
        return;
      }
      if (["string_literal", "raw_string_literal", "char_literal"].includes(node.type)) {
        blank(node);
        return;
      }
      for (const child of node.children) walk(child);
    };
    walk(tree.rootNode);
    for (const [from, to] of tests) {
      for (let row = from; row <= to; row += 1) code[row] = [];
    }
    const tested = new Set(tests.flatMap(([from, to]) => Array.from({ length: to - from + 1 }, (_, at) => from + at)));
    return code.map((characters, row) => ({
      code: characters.join(""),
      comment: comment[row],
      loop: loops.has(row) && !tested.has(row),
    }));
  } finally {
    tree.delete();
  }
}

/** The condition of a while or of a three-part for that opens on the line, or null. */
function nativeCondition(code) {
  const head = /\b(while|for)\s*\(/.exec(code);
  if (head === null) return null;
  let depth = 1;
  let at = head.index + head[0].length;
  const start = at;
  for (; at < code.length && depth > 0; at += 1) {
    if (code[at] === "(") depth += 1;
    else if (code[at] === ")") depth -= 1;
  }
  const inside = code.slice(start, depth === 0 ? at - 1 : at);
  if (head[1] === "while") return inside;
  const parts = inside.split(";");
  return parts.length === 3 ? parts[1] : null;
}

/** The lines of an Objective-C or C source as `{ code, comment, loop }`, split at the first `//` of a line. */
function nativeLines(text) {
  return text.split("\n").map((line) => {
    const at = line.indexOf("//");
    const block = /^\s*(\/\*|\*)/.test(line);
    const code = block ? "" : at < 0 ? line : line.slice(0, at);
    const comment = block ? line : at < 0 ? "" : line.slice(at);
    return { code, comment, loop: NATIVE_CLOCK.test(nativeCondition(code) ?? "") };
  });
}

/**
 * The reason of the timer at `row`, from the comment of its line or of the comment lines directly above it: `{ kind }`, or
 * null.
 */
function reasonOf(lines, row) {
  const candidates = [lines[row].comment];
  for (let above = row - 1; above >= 0 && lines[above].code.trim() === "" && lines[above].comment !== ""; above -= 1) {
    candidates.push(lines[above].comment);
  }
  for (const comment of candidates) {
    const match = REASON.exec(commentText(comment));
    if (match) return { kind: match[1] ?? match[3] };
  }
  return null;
}

/** The kind of a product source: rust, native, or null for a file the check does not read. */
export function timerSourceKind(path) {
  if (!PRODUCT_FOLDERS.some((folder) => path.startsWith(folder)) || path.includes("/tests/")) return null;
  if (path.endsWith(".rs")) return "rust";
  if (/\.(m|c|h)$/.test(path)) return "native";
  return null;
}

/** The timers of a source without a valid reason and its malformed reasons, as `{ line, text, problem }`, line counted from 1. */
export async function timerViolations(kind, text) {
  const lines = kind === "rust" ? await rustLines(text) : nativeLines(text);
  const sources = text.split("\n");
  const patterns = kind === "rust" ? [...RUST_TIMERS] : NATIVE_TIMERS;
  if (kind === "rust") {
    const imported = new Set();
    for (const use of text.matchAll(/\buse\s+(?:tokio::time|std::thread)::(?:\{([^}]*)\}|(\w+(?:\s+as\s+\w+)?))/g)) {
      for (const part of (use[1] ?? use[2]).split(",")) {
        const [name, alias] = part.trim().split(/\s+as\s+/);
        if (IMPORTED.includes(name)) imported.add(alias ?? name);
      }
    }
    for (const name of imported) patterns.push(new RegExp(`(?<![\\w.:])${name}\\s*\\(`));
  }
  const violations = [];
  lines.forEach(({ code, comment, loop }, row) => {
    const source = sources[row].trim();
    if (comment !== "") {
      const written = commentText(comment);
      if (MARKER_WORD.test(written) && !REASON.test(written)) {
        violations.push({ line: row + 1, text: source, problem: "opens a timer reason in another form than timer after|bound|clock <event>: <reason> or timer port: <reason>" });
      }
    }
    if (!loop && !patterns.some((pattern) => pattern.test(code))) return;
    if (reasonOf(lines, row) === null) {
      violations.push({ line: row + 1, text: source, problem: `${loop ? "loops on a clock" : "is a timer"} without a stated reason` });
    }
  });
  return violations;
}

/** The violations of the tracked product sources of a repository as `path:line: <problem>: <source line>`. */
export async function auditTimers(repository = root) {
  const files = execFileSync("git", ["ls-files", "-z", ...PRODUCT_FOLDERS], { cwd: repository, encoding: "utf8" })
    .split("\0")
    .filter(Boolean);
  const errors = [];
  for (const path of files) {
    const kind = timerSourceKind(path);
    if (kind === null) continue;
    for (const violation of await timerViolations(kind, readFileSync(join(repository, path), "utf8"))) {
      errors.push(`${path}:${violation.line}: ${violation.problem}: ${violation.text}`);
    }
  }
  return errors;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const errors = await auditTimers();
  if (errors.length > 0) {
    console.error(errors.join("\n"));
    console.error(`${errors.length} timers state no reason (docs/spec/vt-core.md#timers)`);
    process.exit(1);
  }
  console.log("Timer check passed");
}

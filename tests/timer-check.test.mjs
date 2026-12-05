// Test of the check that every timer of the product sources states why it is a timer (docs/spec/vt-core.md#timers), in the form of
// core F1874 and the terminal plugin P273.
import assert from "node:assert/strict";
import test from "node:test";
import { auditTimers, timerSourceKind, timerViolations } from "../scripts/check-timers.mjs";

const lines = async (kind, text) => (await timerViolations(kind, text)).map(({ line, problem }) => [line, problem]);
const NONE = "is a timer without a stated reason";
const FORM = "opens a timer reason in another form than timer after|bound|clock <event>: <reason> or timer port: <reason>";

test("a timer without a reason fails, and a reason of the three kinds or of a port passes", { timeout: 10000 }, async () => {
  const rust = [
    "fn f(receiver: Receiver<()>, at: Instant) {",
    "    std::thread::sleep(BEAT);",
    "    // timer bound flush answer: the answer of the writer to a flush may never come.",
    "    receiver.recv_timeout(LIMIT);",
    "    receiver.recv_timeout(LIMIT); // timer after an event: the batch gathers the events after the first one.",
    "    // timer clock stall beat: a stalled runtime gives no event, so the watch reads the clock.",
    "    let mut beat = tokio::time::interval(BEAT);",
    "    // timer port: the delay of a caller, which states the reason of its own wait.",
    "    tokio::time::sleep_until(at);",
    "    tokio::time::timeout(LIMIT, closing);",
    "}",
  ].join("\n");
  assert.deepEqual(await lines("rust", rust), [[2, NONE], [10, NONE]]);
});

test("a reason without its event, of another kind, too short or in the former form fails and accepts nothing", { timeout: 10000 }, async () => {
  const rust = [
    "fn f() {",
    "    // timer after: a burst of keys of the field.",
    "    std::thread::sleep(BEAT);",
    "    // timer poll every second: the state of the tab.",
    "    std::thread::sleep(BEAT);",
    "    // timer after the input event: short.",
    "    std::thread::sleep(BEAT);",
    "    // timer(coalesce): the batch after the first event.",
    "    std::thread::sleep(BEAT);",
    "    // Timer after resize: the size is sent once the drag ends.",
    "    std::thread::sleep(BEAT);",
    "}",
  ].join("\n");
  assert.deepEqual(await lines("rust", rust), [
    [2, FORM], [3, NONE], [5, NONE], [6, FORM], [7, NONE], [9, NONE], [10, FORM], [11, NONE],
  ]);
});

test("the reason is read from the comment lines directly above the timer, not across code", { timeout: 10000 }, async () => {
  const rust = [
    "fn f() {",
    "    // timer clock stall beat: a stalled runtime gives no event, so the watch reads the clock.",
    "    // default: a second comment line of the block.",
    "    std::thread::sleep(BEAT);",
    "    // timer clock stall beat: a stalled runtime gives no event, so the watch reads the clock.",
    "    let x = 1;",
    "    std::thread::sleep(BEAT);",
    "}",
  ].join("\n");
  assert.deepEqual(await lines("rust", rust), [[7, NONE]]);
});

test("a timer of tokio::time or std::thread that a source imports by name is a timer", { timeout: 10000 }, async () => {
  const rust = [
    "use tokio::time::{Duration, timeout};",
    "use std::thread::sleep as pause;",
    "fn f() {",
    "    timeout(Duration::from_secs(5), read());",
    "    pause(BEAT);",
    "    let due = sleep(&out);",
    "    self.timeout(LIMIT);",
    "}",
  ].join("\n");
  assert.deepEqual(await lines("rust", rust), [[4, NONE], [5, NONE]]);
});

test("a loop whose condition reads a clock is a timer; a clock read in a body or outside a loop condition is not", { timeout: 10000 }, async () => {
  const rust = [
    "fn f() {",
    "    while Instant::now() < deadline { step(); }",
    "    while started.elapsed() < LIMIT {",
    "        step();",
    "    }",
    "    // timer bound first frame: a frame that never comes ends the wait at the deadline of the step.",
    "    while Instant::now() < deadline { step(); }",
    "    while queue.len() > 0 { let at = Instant::now(); run(queue.pop(), at); }",
    "    for entry in entries { stamp(entry, Instant::now()); }",
    "    let late = last_input.is_some_and(|input| input.elapsed() < INPUT_WINDOW);",
    "}",
  ].join("\n");
  assert.deepEqual(await lines("rust", rust), [[2, "loops on a clock without a stated reason"], [3, "loops on a clock without a stated reason"]]);
  const native = [
    "while (mach_absolute_time() < end) step();",
    "for (int i = 0; CACurrentMediaTime() < end; i++) step();",
    "for (int i = 0; i < count; i++) stamp(i, mach_absolute_time());",
  ].join("\n");
  assert.deepEqual(await lines("native", native), [[1, "loops on a clock without a stated reason"], [2, "loops on a clock without a stated reason"]]);
});

test("tests, string literals and comments hold no timer", { timeout: 10000 }, async () => {
  const rust = [
    'fn f() { let s = "sleep(1) recv_timeout(x) while Instant::now() < end"; } // thread::sleep(BEAT)',
    "/// Waits with recv_timeout(limit).",
    "#[cfg(test)]",
    "mod tests {",
    "    fn g() { std::thread::sleep(BEAT); while Instant::now() < end {} }",
    "}",
    "#[cfg(test)]",
    "fn h() { std::thread::sleep(BEAT); }",
    "fn measured(started: Instant) -> u64 { started.elapsed().as_micros() as u64 }",
  ].join("\n");
  assert.deepEqual(await lines("rust", rust), []);
});

test("the native sources are read for their timers", { timeout: 1000 }, async () => {
  const native = [
    "dispatch_after(when, queue, block);",
    "// timer after a change: the frame waits for the changes that follow the first one.",
    "dispatch_after(when, queue, block);",
    'NSLog(@"x"); // NSTimer in a comment',
  ].join("\n");
  assert.deepEqual(await lines("native", native), [[1, NONE]]);
});

test("the product sources are the Rust and native files of the two source folders", { timeout: 1000 }, () => {
  assert.equal(timerSourceKind("vt-core/src/events.rs"), "rust");
  assert.equal(timerSourceKind("vt-core/src/platform/darwin/frame.m"), "native");
  assert.equal(timerSourceKind("vt-alacritty/src/main.rs"), "rust");
  assert.equal(timerSourceKind("vt-core/tests/events/writer_wake_test.rs"), null);
  assert.equal(timerSourceKind("vt-core/examples/measure_program_redraw.rs"), null);
  assert.equal(timerSourceKind("scripts/check-timers.mjs"), null);
});

test("every timer of the product sources states its reason", { timeout: 30000 }, async () => {
  assert.deepEqual(await auditTimers(), []);
});

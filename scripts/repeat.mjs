#!/usr/bin/env node
// Runs a command COUNT times and reports each run with its elapsed time; the first failing run prints its output and fails
// (S200). make repeat runs the runner of make test through it, which runs each test in its own process. The script runs the
// same with the sh of macOS and Linux and with the cmd.exe of an ordinary Windows (S331).
//
//   node scripts/repeat.mjs <count> <program> [<argument>...]
import { spawnSync } from "node:child_process";

const [count, program, ...args] = process.argv.slice(2);
if (!/^[1-9][0-9]*$/.test(count ?? "") || !program) {
  process.stderr.write("make repeat requires COUNT=<n> with n >= 1\n");
  process.exit(2);
}
const total = Number(count);
for (let run = 1; run <= total; run += 1) {
  const started = Date.now();
  // A run keeps its output and its errors, which a failed run prints in that order.
  const result = spawnSync(program, args, { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"], maxBuffer: 1 << 30 });
  const seconds = Math.round((Date.now() - started) / 1000);
  if (result.error || result.status !== 0) {
    process.stdout.write(result.stdout ?? "");
    process.stdout.write(result.stderr ?? "");
    if (result.error) process.stdout.write(`${result.error.message}\n`);
    process.stdout.write(`FAIL run ${run} of ${total} after ${seconds} s\n`);
    process.exit(1);
  }
  process.stdout.write(`PASS run ${run} of ${total} in ${seconds} s\n`);
}

// A reporter of node --test that writes every event of a run as one JSON line, in the order in which the run reports them (S318):
// the time, the type, the file, the name and the nesting of the test, its duration, the error of a failure with its code, its
// cause and its stack, and the text that a test file wrote on its standard output or error. The human reporter of make test
// prints the failures only at the end of the run, so a run that ends before that end leaves no cause in its output; this file
// holds each event as it came.
//
// A test file that ends before its tests end is a failure of the file, whose error holds how its process ended. On macOS and
// Linux a signal ends it, and the error holds the signal, such as SIGTERM, and no exit code. Windows has no signals: node ends
// a process that it sends SIGTERM, SIGINT or SIGKILL with TerminateProcess and the exit status 1, so the error holds the exit
// code 1 and no signal (S329-5).
//
//   node --test --test-reporter=spec --test-reporter-destination=stdout \
//     --test-reporter=./scripts/node-test-events.mjs --test-reporter-destination=<file> tests/

import path from "node:path";

/** The fields of an error of a failed test, which node wraps in an error of the test with the original as its cause. */
function errorFields(error) {
  if (!error) return undefined;
  const cause = error.cause;
  return {
    message: error.message,
    code: error.code,
    failureType: error.failureType,
    exitCode: error.exitCode,
    signal: error.signal,
    cause: cause instanceof Error || (cause && typeof cause === "object")
      ? { message: cause.message, code: cause.code, name: cause.name, stack: cause.stack }
      : cause,
  };
}

export default async function* nodeTestEvents(source) {
  for await (const event of source) {
    const data = event.data ?? {};
    yield `${JSON.stringify({
      at: new Date().toISOString(),
      type: event.type,
      // node names the file of an output event relative to the folder of the run, and the file of a test absolute.
      file: data.file === undefined ? undefined : path.resolve(data.file),
      name: data.name,
      nesting: data.nesting,
      duration_ms: data.details?.duration_ms,
      error: errorFields(data.details?.error),
      message: data.message,
      count: data.count,
    })}\n`;
  }
}

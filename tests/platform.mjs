// The parts of the node tests that differ between Windows and the Unix systems, so that each test states one contract and
// runs on every platform (S329-5). The name of this file matches no test pattern of `node --test`.
import { spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, existsSync, readFileSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

export const windows = process.platform === "win32";

/** The root folder of the repository as a path of the system. */
export const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

/**
 * The file of a declared executable path: the path itself on macOS and Linux, and the path with `.exe` on Windows (core
 * docs/spec/sidecars.md#executable-file).
 */
export function executableFile(declared) {
  return windows ? `${declared}.exe` : declared;
}

/** The shell that a test opens a session with: the command interpreter of ComSpec on Windows (core contract case
 * `platform.windows.login-shell.is-the-command-interpreter`), and /bin/sh elsewhere. */
export function testShell() {
  if (!windows) return "/bin/sh";
  const comspec = process.env.ComSpec;
  if (!comspec || !path.isAbsolute(comspec)) throw new Error(`ComSpec is not an absolute path: ${JSON.stringify(comspec)}`);
  return comspec;
}

/** The key of the line that a test types into a shell: a terminal sends a carriage return for Enter, and the Unix terminal
 * driver reads it as a line feed, so `\r` ends the line of /bin/sh and of cmd. */
export const ENTER = "\r";

/**
 * The command of `sok-check` of the kit release that package.json pins: node with the program that its `bin` names, because
 * the file of node_modules/.bin is a shell script, which Windows does not start.
 */
export function sokCheck() {
  const require = createRequire(path.join(root, "package.json"));
  const manifest = require.resolve("@soksak/kit/package.json");
  const bin = JSON.parse(readFileSync(manifest, "utf8")).bin["sok-check"];
  return [process.execPath, path.join(path.dirname(manifest), bin)];
}

/** The name of the variable that holds PATH in an environment: Windows reads environment names without letter case. */
export function pathKey(env = process.env) {
  return Object.keys(env).find((key) => key.toUpperCase() === "PATH") ?? "PATH";
}

/** An environment that is env with the folders put before its PATH. */
export function withPathFirst(env, folders) {
  const key = pathKey(env);
  const result = { ...env };
  result[key] = [...folders, env[key]].filter(Boolean).join(path.delimiter);
  return result;
}

/** The variable that names the home folder in which rustup puts `.cargo`: USERPROFILE on Windows and HOME elsewhere. */
export const HOME_VARIABLE = windows ? "USERPROFILE" : "HOME";

/**
 * The variables of an environment that a program of the system needs to start and that a test with its own environment keeps:
 * none on macOS and Linux, and on Windows OS, which the Makefile reads, the system folder, the program extensions and the
 * temporary folders, without which the sh of Git and node do not start.
 */
export function systemEnvironment() {
  if (!windows) return {};
  const kept = {};
  for (const [key, value] of Object.entries(process.env)) {
    if (["OS", "SYSTEMROOT", "WINDIR", "COMSPEC", "PATHEXT", "TEMP", "TMP"].includes(key.toUpperCase())) kept[key] = value;
  }
  return kept;
}

/** The absolute path of a program on the PATH of this process, which a test runs with an environment of another PATH. */
export function programOnPath(name) {
  const result = windows
    ? spawnSync("where", [name], { encoding: "utf8" })
    : spawnSync("/bin/sh", ["-c", `command -v ${name}`], { encoding: "utf8" });
  const found = result.status === 0 ? result.stdout.split(/\r?\n/).find(Boolean) : undefined;
  if (!found) throw new Error(`${name} is not on PATH: ${result.stderr ?? result.error}`);
  return found;
}

/**
 * The make that runs the Makefile: /usr/bin/make on macOS and Linux, where it is the GNU Make 3.81 of macOS whose lookup of a
 * recipe program S164 describes, and the GNU make on PATH on Windows, which runs the recipes with sh when it finds sh on PATH
 * and otherwise with cmd.exe or as programs.
 */
export function makeProgram() {
  return windows ? programOnPath("make") : "/usr/bin/make";
}

/** The folders that a test with its own PATH keeps so that make runs its recipes: /usr/bin and /bin, and on Windows the system
 * folder, as an ordinary Windows has it, without sh; and on every platform the folder of node, which the Makefile runs by name
 * in its values and recipes, as every checkout that runs make has it (S331). */
export function shellFolders() {
  if (!windows) return ["/usr/bin", "/bin", path.dirname(process.execPath)];
  const system = path.join(process.env.SystemRoot ?? process.env.SYSTEMROOT ?? "C:\\Windows", "System32");
  return [system, path.dirname(process.execPath)];
}

/** An environment that is env without the folders of PATH that hold sh, as the PATH of an ordinary Windows (S331). */
export function withoutSh(env = process.env) {
  const key = pathKey(env);
  const folders = (env[key] ?? "").split(path.delimiter).filter((folder) => folder && !existsSync(path.join(folder, "sh.exe")));
  return { ...env, [key]: folders.join(path.delimiter) };
}

/** The output of a program with the line ends of Unix: make for Windows writes `\r\n`. */
export function lines(text) {
  return text.replace(/\r\n/g, "\n");
}


/**
 * Writes a program `name` into folder, started by its name like the program that it stands in for, which runs `body`, the
 * text of an async JavaScript function body, with `write(stream, text)`, which resolves when the stream took the text; the body
 * ends with `process.exit(<status>)`. It returns the file and the variables that its environment needs.
 *
 * On macOS and Linux the program is a node script with a `#!` line of this node. Windows starts no script by its name, so there
 * the program is a copy of node named `<name>.exe`, and NODE_OPTIONS imports a module that runs the body before node reads the
 * arguments as a script; the module runs it only in a process whose executable has that name, so a node that this process
 * starts with that environment runs as usual. The copy of node answers `--version` itself, before it imports the module.
 */
export function nodeProgram(folder, name, body) {
  const run = `const write = (stream, text) => new Promise((resolve) => stream.write(text, resolve));\n${body}\n`;
  if (!windows) {
    const file = path.join(folder, name);
    writeFileSync(file, `#!${process.execPath}\n(async () => {\n${run}})();\n`);
    chmodSync(file, 0o755);
    return { file, env: {} };
  }
  const file = path.join(folder, `${name}.exe`);
  copyFileSync(process.execPath, file);
  const module = path.join(folder, `${name}-program.mjs`);
  writeFileSync(module, [
    `import { basename } from "node:path";`,
    `if (basename(process.execPath).toLowerCase() === ${JSON.stringify(`${name}.exe`)}) {`,
    run,
    "}",
    "",
  ].join("\n"));
  return { file, env: { NODE_OPTIONS: `--import ${JSON.stringify(pathToFileURL(module).href)}` } };
}

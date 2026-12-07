#!/usr/bin/env node
// The file steps of the make recipes, which run the same with the sh of macOS and Linux and with the cmd.exe of an ordinary
// Windows, which has no mkdir -p and no cp (S331):
//
//   node scripts/files.mjs mkdir <folder>         creates the folder and its missing parents
//   node scripts/files.mjs copy <file> <target>   copies the file to the target path, with its mode
import { copyFileSync, mkdirSync } from "node:fs";

const [step, ...paths] = process.argv.slice(2);
if (step === "mkdir" && paths.length === 1) {
  mkdirSync(paths[0], { recursive: true });
} else if (step === "copy" && paths.length === 2) {
  copyFileSync(paths[0], paths[1]);
} else {
  process.stderr.write("usage: node scripts/files.mjs mkdir <folder> | copy <file> <target>\n");
  process.exit(2);
}

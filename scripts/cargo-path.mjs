#!/usr/bin/env node
// Prints the path of the cargo that make runs on Windows, with forward slashes, or nothing when there is none: cargo.exe in the
// bin folder of <cargo-home>, where rustup installs it (S165), else the first cargo.exe on PATH. make on Windows runs a recipe
// line without shell characters as a program, which it starts by its full path, and an ordinary Windows has no sh to find it
// (S331).
//
//   node scripts/cargo-path.mjs <cargo-home>
import { existsSync } from "node:fs";
import path from "node:path";

const [home] = process.argv.slice(2);
const key = Object.keys(process.env).find((name) => name.toUpperCase() === "PATH") ?? "PATH";
const folders = [home ? path.join(home, "bin") : "", ...(process.env[key] ?? "").split(path.delimiter)].filter(Boolean);
const found = folders.map((folder) => path.join(folder, "cargo.exe")).find((file) => existsSync(file));
if (found) process.stdout.write(path.resolve(found).replaceAll("\\", "/"));

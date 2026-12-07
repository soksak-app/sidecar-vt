# Test, build, and release of the terminal engine sidecar repository (docs/features.md).
# The release is the npm pack file of vt-alacritty.
.PHONY: install test build release check-cargo release-candidate repeat check-range install-hooks measure-program-redraw

# rustup installs cargo in $(CARGO_HOME)/bin, and in ~/.cargo/bin when CARGO_HOME is unset; a GitHub runner sets CARGO_HOME
# elsewhere (S165). rustup adds that folder to the shell profile, which the shell of make does not read (S164).
# GNU Make 3.81 runs a recipe line without shell characters itself and looks its program up in its own PATH, not in the
# exported one, and $(shell) does not receive the exported PATH either; so cargo is resolved once with that PATH and every
# recipe runs $(CARGO). check-cargo stops a target that runs cargo when none was found (S164).
# The recipes and the $(shell) calls that run on Windows run with cmd.exe as well as with sh: GNU Make for Windows runs them
# with sh when it finds sh on PATH and otherwise with cmd.exe or as a program, and an ordinary Windows has no sh. So they hold
# no syntax of a POSIX shell, quote with double quotes, set no variable before a command, and run the file steps through node
# (S331). The targets of macOS alone keep their sh.
ifeq ($(OS),Windows_NT)
# On Windows rustup reads the home folder from USERPROFILE, and PATH separates its folders with `;`. make runs a recipe line
# without shell characters as a program, which it starts by its full path, so scripts/cargo-path.mjs writes the path of cargo.
CARGO_HOME ?= $(USERPROFILE)/.cargo
export PATH := $(CARGO_HOME)/bin;$(PATH)
CARGO := $(shell node scripts/cargo-path.mjs "$(CARGO_HOME)")
# Cargo names an executable <name>.exe for a Windows target, and the declared path of the sidecar has no extension (core
# docs/spec/sidecars.md#executable-file).
EXE = .exe
else
SYSTEM := $(shell uname -s)
CARGO_HOME ?= $(HOME)/.cargo
export PATH := $(CARGO_HOME)/bin:$(PATH)
CARGO := $(shell PATH="$(PATH)" command -v cargo)
EXE =
endif

# The oldest macOS that the sidecar runs on, the value of core (core Makefile MACOS_MINIMUM). Every command that runs Cargo,
# and the node tests that start Cargo, give it as MACOSX_DEPLOYMENT_TARGET, which cc reads for the Objective-C objects and
# rustc reads for the link (S163).
MACOS_MINIMUM = 14.4
# cmd.exe takes no variable before a command, and the value concerns macOS alone, so the commands of Windows set none (S331).
ifneq ($(OS),Windows_NT)
MACOS_ENV = MACOSX_DEPLOYMENT_TARGET=$(MACOS_MINIMUM)
endif
# Each command that runs Cargo runs under scripts/check-link.mjs, which fails it when the linker linked an object built for a
# newer macOS than MACOS_MINIMUM and passes the other linker lines; cargo-nextest runs under scripts/nextest-run.mjs, which
# applies the same check (S163).
CHECK_LINK = node scripts/check-link.mjs
PROFILE ?= debug
# The folder where Cargo writes; build copies the executables from it. A value from the environment or the command line reaches Cargo too.
CARGO_TARGET_DIR ?= target
CARGO_PROFILE = $(if $(filter release,$(PROFILE)),--release,)
FEATURES ?=
CARGO_FEATURE_ARGS = $(if $(strip $(FEATURES)),--features $(FEATURES))
# The platform key of the release (core docs/spec/installation.md#sidecar-release).
PLATFORM := $(shell node -p "(process.platform === 'win32' ? 'windows' : process.platform) + '-' + process.arch")

# sok-check events of the kit release that package.json pins applies the event source rules to the sources
# (docs/spec/logging.md#event-sources with event-sources.json) and checks the emit sites that the emitters of event-sources.json declare against
# the catalog vt-alacritty/events.json.

ifeq ($(SYSTEM),Darwin)
PROCESS_IDENTITY_PKGCONFIG = $(shell node -e 'const path=require("node:path");const {createRequire}=require("node:module");const r=createRequire(path.join(process.cwd(),"package.json"));process.stdout.write(path.join(path.dirname(r.resolve("@soksak/native-process-identity-darwin/package.json")),"lib/pkgconfig"))')
PROCESS_IDENTITY_ENV = PKG_CONFIG_PATH="$(PROCESS_IDENTITY_PKGCONFIG)$(if $(PKG_CONFIG_PATH),:$(PKG_CONFIG_PATH))"
.PHONY: check-process-identity
check-process-identity:
	@node -e 'const fs=require("node:fs");const path=require("node:path");const {createRequire}=require("node:module");const r=createRequire(path.join(process.cwd(),"package.json"));const root=path.dirname(r.resolve("@soksak/native-process-identity-darwin/package.json"));for(const f of ["include/soksak_process_identity.h","lib/libsoksak-process-identity.a","lib/pkgconfig/soksak-process-identity.pc"]){if(!fs.existsSync(path.join(root,f)))throw new Error(`native process identity package is missing ${f}`)}'
build: check-process-identity
endif

check-cargo:
	@node -e "if (process.argv[1] === '') { process.stderr.write(process.argv[2] + '\n'); process.exit(1) }" "$(CARGO)" "make: cargo is on neither PATH nor $(CARGO_HOME)/bin; rustup installs it there"
build test repeat measure-program-redraw: check-cargo

# The installation stage (core docs/spec/plugins.md#repositories): it installs the locked dependencies; the tests, checks and packs consume them without installing.
install:
	pnpm install --frozen-lockfile

# rustfmt, unit tests, the engine trace test of the diagnostics build and clippy without warnings run first; then
# the built service checks connection recovery (scripts/verify-vt-recovery.mjs) and the protocol inventory is
# compared with the engine (scripts/check-terminal-protocol-inventory.mjs).
# Each Rust test runs under cargo-nextest through scripts/nextest-run.mjs, which prints a running line before each result;
# cargo-nextest reports the elapsed time and applies the limit of each test from .config/nextest.toml (S76, S76-1).
# make test runs no doc test: cargo-nextest does not run them and cargo test --doc has no per-test time or limit, so
# the usage of a Rust type is a unit test (S76-2).
# The time of a make run and the process that read it, in the name of the event file of its node tests (S318); make reads it
# once, before the recipe runs.
TEST_RUN_STAMP := $(shell node -p "new Date().toISOString().slice(0, 19).replace(/[-:]/g, '') + '-' + process.pid")
# scripts/nextest-run.mjs builds the tests without incremental data (CARGO_INCREMENTAL=0).
NEXTEST_COMMAND = node scripts/nextest-run.mjs --config-file .config/nextest.toml --no-fail-fast
NEXTEST = $(PROCESS_IDENTITY_ENV) $(MACOS_ENV) $(NEXTEST_COMMAND)
test: build
	$(CARGO) fmt --all --check
	$(NEXTEST) --workspace
	$(NEXTEST) -p soksak-sidecar-vt-core --features diagnostics --test engine_trace_test
	$(NEXTEST) -p soksak-sidecar-vt-core --features diagnostics --test serve_contract
	$(NEXTEST) -p soksak-sidecar-vt-core --features fault-injection --test fault_injection
	$(NEXTEST) -p soksak-sidecar-vt-core --features fault-injection --test serve_contract -E "test(=a_failed_draw_keeps_the_screen_unsent_so_the_next_frame_names_it)"
	$(PROCESS_IDENTITY_ENV) $(MACOS_ENV) $(CHECK_LINK) $(CARGO) clippy --workspace --all-targets --features diagnostics -- -D warnings
	pnpm exec sok-check events --config event-sources.json --catalog vt-alacritty/events.json .
	node scripts/files.mjs mkdir $(CARGO_TARGET_DIR)/test-runs
	$(MACOS_ENV) node --test --test-reporter=spec --test-reporter-destination=stdout --test-reporter=./scripts/node-test-events.mjs --test-reporter-destination=$(CARGO_TARGET_DIR)/test-runs/node-events-$(TEST_RUN_STAMP).jsonl tests/
	pnpm exec sok-check docs
	pnpm exec sok-check commands

# `FEATURES=diagnostics` enables the diagnostic service build; the runtime trace remains opt-in.
# Uses vt-alacritty/build/sok-vt-alacritty, which sidecar.json points to.
build:
	$(PROCESS_IDENTITY_ENV) $(MACOS_ENV) $(CHECK_LINK) $(CARGO) build $(CARGO_PROFILE) $(CARGO_FEATURE_ARGS) -p soksak-sidecar-vt-alacritty
	node scripts/files.mjs mkdir vt-alacritty/build
	node scripts/files.mjs copy $(CARGO_TARGET_DIR)/$(PROFILE)/sok-vt-alacritty$(EXE) vt-alacritty/build/sok-vt-alacritty$(EXE)
	node scripts/files.mjs copy $(CARGO_TARGET_DIR)/$(PROFILE)/sok-vt-replay$(EXE) vt-alacritty/build/sok-vt-replay$(EXE)

# scripts/pack.mjs writes the npm pack file of vt-alacritty into OUT and names it with the platform key.
release: build
	$(if $(OUT),,@node -e "process.stderr.write('make release OUT=<folder>\n'); process.exit(2)")
	node scripts/pack.mjs "$(OUT)" "$(PLATFORM)"

# Build and verify the local diagnostic candidate as one operation. Ordinary release stays non-diagnostic. The target runs on
# macOS alone, with its sh.
release-candidate:
	$(if $(filter Darwin,$(SYSTEM)),,@node -e "process.stderr.write('release-candidate requires macOS\n'); process.exit(2)")
	@test -n "$(OUT)" || { echo "make release-candidate OUT=<folder>" >&2; exit 2; }
	@mkdir -p "$(OUT)"
	@test -z "$$(find "$(OUT)" -maxdepth 1 -type f -name 'soksak-sidecar-vt-alacritty-*.tgz' -print -quit)" || { echo "release-candidate requires an output folder without an existing VT release" >&2; exit 2; }
	$(MAKE) release PROFILE=$(PROFILE) FEATURES=diagnostics OUT="$(OUT)"
	@release="$$(find "$(OUT)" -maxdepth 1 -type f -name 'soksak-sidecar-vt-alacritty-*.tgz' -print)"; \
	  test -n "$$release" || { echo "release-candidate found no VT release in $(OUT)" >&2; exit 2; }; \
	  test "$$(printf '%s\n' "$$release" | wc -l | tr -d ' ')" = 1 || { echo "release-candidate found multiple VT releases in $(OUT)" >&2; exit 2; }; \
	  SOKSAK_DIAGNOSTIC_PACKAGE_RELEASE="$$release" node --test --test-concurrency=1 tests/versions.test.mjs tests/diagnostic_package.test.mjs

# The commit messages and the checklist history of RANGE, because a published commit is kept; make test runs the format check.
# CI runs it on the commits since the previous release tag (core docs/spec/installation.md#release-checks).
# Example: make check-range RANGE=origin/main..HEAD
check-range:
	$(if $(RANGE),,@node -e "process.stderr.write('make check-range RANGE=<revision range>\n'); process.exit(2)")
	pnpm exec sok-check commits "$(RANGE)"
	pnpm exec sok-check docs --range "$(RANGE)"

# Repeats the tests of PACKAGE, or only the test TEST, COUNT times and reports each run with its elapsed time; the
# first failing run prints its output and fails. FEATURES selects the package features used by each run. Each run goes
# through the runner of make test, which runs each test in its own process, because the tests that measure the
# allocations of their process require that no other test runs in it (S200). scripts/repeat.mjs makes the runs and checks COUNT.
repeat:
	$(if $(PACKAGE),,@node -e "process.stderr.write('make repeat PACKAGE=<package> COUNT=<n> [TEST=<name>] [FEATURES=<features>]\n'); process.exit(2)")
	$(PROCESS_IDENTITY_ENV) $(MACOS_ENV) node scripts/repeat.mjs "$(COUNT)" $(NEXTEST_COMMAND) -p $(PACKAGE) $(CARGO_FEATURE_ARGS) $(if $(TEST),-E "test(=$(TEST))")

# Measures the output of less, vim and htop after a scroll of BY cursor keys in a real PTY, REPEATS times without and with a load of one
# yes process for each processor, for the quiet interval of the program scroll (core docs/spec/terminal-read.md#program-scroll, S211):
# the largest time to the first output and the largest gap between the outputs of one redraw, in milliseconds and in display frames at
# the refresh rate of each screen of the system, which the recipe reads from NSScreen. It judges no value and gates nothing
# (vt-core/examples/measure_program_redraw.rs). The target runs on macOS alone, with its sh.
measure-program-redraw:
	$(if $(filter Darwin,$(SYSTEM)),,@node -e "process.stderr.write('measure-program-redraw requires macOS\n'); process.exit(2)")
	@rates="$$(osascript -l JavaScript -e "ObjC.import('AppKit'); ObjC.unwrap(\$$.NSScreen.screens).map(s => s.maximumFramesPerSecond).join(',')")" && \
	  test -n "$$rates" || { echo "measure-program-redraw read no refresh rate of a screen" >&2; exit 1; }; \
	  for load in "" --load; do \
	    $(PROCESS_IDENTITY_ENV) MACOSX_DEPLOYMENT_TARGET=$(MACOS_MINIMUM) CARGO_INCREMENTAL=0 $(CARGO) run --quiet --release -p soksak-sidecar-vt-core --example measure_program_redraw -- \
	      --refresh-rates "$$rates" $(if $(PROGRAMS),--programs $(PROGRAMS)) --repeats $(or $(REPEATS),20) --by $(or $(BY),50) $$load || exit 1; \
	  done

# Sets this repository to use .githooks, which checks commit messages and records at commit time.
install-hooks:
	@git config core.hooksPath .githooks

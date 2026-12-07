# Terminal engine sidecar

[한국어](README.ko.md)

`@soksak/sidecar-vt-alacritty`: the crates `vt-core` (PTY sessions, shell integration, inline images) and `vt-alacritty` (the terminal engine and the persistent service). The protocol and the host contract are defined in the soksak core specification (`docs/spec/sidecars.md`).

```sh
make test                 # tests
make build                # the executable that sidecar.json names
make release OUT=<folder> SOK=<core>/target/debug/sok   # the release for this platform
make install-hooks                # once after cloning: check commit messages and records at commit time
```

The service starts with `sok-vt-alacritty --service-dir <dir> --log-dir <dir>`; both options are required. It writes its events to `<log-dir>/vt-<boot>.jsonl`, and [events.json](vt-alacritty/events.json) declares them. The release also carries `sok-vt-replay`, the replay executable that `sidecar.json` declares: it rebuilds the screens of a session from the stored inputs and prints the screen hash of each frame record.

The checklist is [docs/features.md](docs/features.md).

## Release

A push to `main` and a pull request run the checks of `.github/workflows/ci.yml`, and a push releases nothing. A person starts a release after verifying it locally with `gh workflow run release.yml -R soksak-app/sidecar-vt --ref main`; the run runs the same checks, and the release gate of the kit releases the version that `vt-alacritty/package.json` declares only when the remote has no tag of it.

The checks and the release build run on a runner of each release platform: `macos-15` for darwin-arm64, `ubuntu-24.04` for linux-x64 and `windows-latest` for windows-x64. On Windows each step runs in the bash of Git for Windows with GNU make; the Makefile names no shell, and its recipes run with cmd.exe on a Windows without sh as well (S331). The release file of windows-x64 holds each executable as `<path>.exe`, because `sidecar.json` names the executables without the extension of Windows (core `docs/spec/sidecars.md#executable-file`).

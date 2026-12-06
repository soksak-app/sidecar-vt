# Local development

[한국어](local-development.ko.md)

The VT sidecar is developed and proved on local builds, in disposable application instances, before anything is released. A release
ends up installed in fixed places. Local development builds the sidecar, the terminal plugin that requires it and core from their local
sources and puts each output directly into those places of an instance, with the files, layout and records that an installation of the
same versions leaves. No local registry index and no `file:` release stands in for an installation. The native package of a build is
linked as [local native package development](local-native-package.md) states.

## Installed place

`<config dir>` is the folder given to the application with `--config-dir`; each disposable instance has its own.

| Built output | Installed place |
| --- | --- |
| `make release PROFILE=release OUT=<folder>`: `soksak-sidecar-vt-alacritty-<version>-<platform>.tgz`, the `npm pack` of `vt-alacritty` with the modes of its files | `<config dir>/sidecars/soksak-sidecar-vt-alacritty/<version>/<platform>/`: `package.json`, `sidecar.json`, `events.json`, `build/sok-vt-alacritty` and `build/sok-vt-replay` (mode 0755), in a folder of mode 0700 |

`<config dir>/plugins/installed.json` holds the record that the installer writes (core [installation layout](https://github.com/soksak-app/core/blob/main/docs/spec/installation.md#installation-layout)):
`sidecars: {"@soksak/sidecar-vt-alacritty": {version, path: "sidecars/soksak-sidecar-vt-alacritty/<version>/<platform>"}}`, present while an
installed plugin, such as terminal, names the sidecar in its `sidecars` with a range that contains the version. Only the folder of the
version in use is kept.

The host starts the service as `sok-vt-alacritty --service-dir <config dir>/services/sok-vt-alacritty --log-dir <config dir>/logs`. A quit
of the application keeps it running with its sessions.

## Taking a new build

The new folder replaces the old one by one rename, so the running service keeps the executable that it runs. The service then ends with
SIGTERM, whether the application runs or not: a running host revives the lost connection and respawns the service from the installed
executable; otherwise the next start does. The sessions of the old service end, and each terminal tab starts a new session. A build of the
same version is never listed as `outdated` in `host.sidecars`, because the version does not change.

## Checks of an instance

- `sidecars/` and `plugins/installed.json` are the same paths, modes, sizes, sha256 and bytes as an installation of the same releases
  with `sok plugin install` of terminal into a scratch configuration folder.
- The running service maps the installed executable (same inode), whose sha256 is the sha256 of `vt-alacritty/build/sok-vt-alacritty`
  of the build; the shell of a terminal tab prints the sha256 of its parent process, which is that executable.

## Local stack scripts

The local stack keeps a worktree per repository at a chosen revision and one Cargo target folder, outside the repositories:
`build.sh vt[@<revision>] [--into <instance>]` runs the release build and, with `--into`, deploys it into the instance and ends its
service; `run.sh <name>` creates and starts an instance with every part deployed; `verify.sh <name>` runs the checks; `stop.sh <name>`
ends the application and its services.

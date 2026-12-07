# 터미널 engine sidecar

[English](README.md)

`@soksak/sidecar-vt-alacritty`: crate `vt-core`(PTY session, shell integration, inline image)와 `vt-alacritty`(terminal engine과 지속 service). 프로토콜과 host 계약은 soksak core spec(`docs/spec/sidecars.md`)이 정한다.

```sh
make test                 # test
make build                # sidecar.json이 가리키는 실행 파일
make release OUT=<folder> SOK=<core>/target/debug/sok   # 이 platform의 release
make install-hooks                # clone 후 한 번: commit 때 commit message와 record를 검사
```

service는 `sok-vt-alacritty --service-dir <dir> --log-dir <dir>`로 시작하며 두 option이 모두 필요하다. event는 `<log-dir>/vt-<boot>.jsonl`에 쓰고, [events.json](vt-alacritty/events.json)이 그 event를 선언한다. release는 `sidecar.json`이 선언하는 replay 실행 파일 `sok-vt-replay`도 담는다. 이 파일은 저장한 입력에서 session의 화면을 다시 만들고 frame 기록마다 화면 hash를 출력한다.

Checklist는 [docs/features.md](docs/features.md)다.

## Release

`main` push와 pull request는 `.github/workflows/ci.yml`의 검사를 실행하고, push는 아무것도 release하지 않는다. 사람이 로컬에서 확인한 뒤 `gh workflow run release.yml -R soksak-app/sidecar-vt --ref main`으로 release를 시작한다. 그 run은 같은 검사를 실행하고, kit의 release gate는 원격에 tag가 없을 때만 `vt-alacritty/package.json`이 선언한 version을 release한다.

검사와 release build는 각 release platform의 runner에서 돈다: darwin-arm64는 `macos-15`, linux-x64는 `ubuntu-24.04`, windows-x64는 `windows-latest`. Windows에서는 각 step이 Git for Windows의 bash와 GNU make로 돈다. Makefile은 shell을 지정하지 않으며, 그 recipe는 sh 없는 Windows의 cmd.exe로도 돈다(S331). 또 `sidecar.json`이 Windows의 확장자 없이 executable을 이름 짓기 때문에(core `docs/spec/sidecars.md#executable-file`) release 파일은 각 executable을 `<path>.exe`로 담는다.

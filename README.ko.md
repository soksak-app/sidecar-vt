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

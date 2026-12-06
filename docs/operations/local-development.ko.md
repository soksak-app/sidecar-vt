# 로컬 개발

[English](local-development.md)

VT sidecar는 릴리즈하기 전에 로컬 빌드로 개발하고 일회용 앱 인스턴스에서 증명한다. 릴리즈한 것은 설치되면 정해진 자리에 들어간다. 로컬
개발은 sidecar, 그것을 요구하는 terminal 플러그인, core를 로컬 소스에서 빌드하고, 각 결과를 인스턴스의 그 자리에 바로 넣는다. 파일, 구조,
기록은 같은 버전을 설치했을 때 남는 것과 같다. 로컬 registry index나 `file:` 릴리즈로 설치를 대신하지 않는다. 빌드의 native 패키지는
[로컬 native 패키지 개발](local-native-package.ko.md)대로 연결한다.

## 설치 자리

`<설정 폴더>`는 앱에 `--config-dir`로 주는 폴더다. 일회용 인스턴스마다 자기 폴더가 있다.

| 빌드 결과 | 설치 자리 |
| --- | --- |
| `make release PROFILE=release OUT=<폴더>`: `soksak-sidecar-vt-alacritty-<버전>-<플랫폼>.tgz`. 파일의 mode를 지킨 `vt-alacritty`의 `npm pack` | `<설정 폴더>/sidecars/soksak-sidecar-vt-alacritty/<버전>/<플랫폼>/`: `package.json`, `sidecar.json`, `events.json`, `build/sok-vt-alacritty`, `build/sok-vt-replay`(mode 0755). 폴더 mode는 0700 |

`<설정 폴더>/plugins/installed.json`에는 설치기가 쓰는 기록이 있다(core [installation layout](https://github.com/soksak-app/core/blob/main/docs/spec/installation.md#installation-layout)):
`sidecars: {"@soksak/sidecar-vt-alacritty": {version, path: "sidecars/soksak-sidecar-vt-alacritty/<버전>/<플랫폼>"}}`. terminal처럼
설치된 플러그인이 그 버전을 담는 범위로 `sidecars`에 이 sidecar를 대는 동안 있다. 쓰는 버전의 폴더만 남긴다.

호스트는 service를 `sok-vt-alacritty --service-dir <설정 폴더>/services/sok-vt-alacritty --log-dir <설정 폴더>/logs`로 시작한다. 앱을
끝내도 service는 session과 함께 계속 돈다.

## 새 빌드를 받는 법

새 폴더는 rename 한 번으로 옛 폴더를 바꾼다. 그래서 실행 중인 service는 자기가 실행하는 실행 파일을 그대로 쓴다. 그 다음 앱이 실행 중이든
아니든 service를 SIGTERM으로 끝낸다. 실행 중인 호스트는 끊긴 연결을 살리고 설치된 실행 파일로 service를 다시 띄운다. 그렇지 않으면 다음
시작이 띄운다. 옛 service의 session은 끝나고, 터미널 탭마다 새 session을 시작한다. 같은 버전의 빌드는 버전이 바뀌지 않으므로
`host.sidecars`에 `outdated`로 나오지 않는다.

## 인스턴스 검사

- `sidecars/`와 `plugins/installed.json`은 같은 릴리즈를 terminal의 `sok plugin install`로 빈 설정 폴더에 설치한 것과 경로, mode, 크기,
  sha256, 바이트가 같다.
- 실행 중인 service는 설치된 실행 파일(같은 inode)을 매핑하고, 그 sha256은 빌드의 `vt-alacritty/build/sok-vt-alacritty`의 sha256이다.
  터미널 탭의 셸은 부모 프로세스의 sha256을 출력하고, 그것이 그 실행 파일이다.

## 로컬 스택 스크립트

로컬 스택은 저장소 밖에 저장소마다 정한 revision의 worktree와 Cargo target 폴더 하나를 둔다: `build.sh vt[@<revision>] [--into <인스턴스>]`는
release 빌드를 하고, `--into`면 인스턴스에 넣고 그 service를 끝낸다. `run.sh <이름>`은 모든 부품을 넣은 인스턴스를 만들고 시작한다.
`verify.sh <이름>`은 검사를 한다. `stop.sh <이름>`은 앱과 service를 끝낸다.

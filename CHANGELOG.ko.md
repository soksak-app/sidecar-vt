# 변경 기록

- S333-1: owned session의 각 attach는, reload 뒤의 반복 attach도, session의 process 목록을 보내므로 그 session을 보이는 tab이 foreground program을 유지한다.
- S332-5: version은 0.0.57이므로 release run이 0.0.56 이후의 작업을 publish한다: 세 runner의 S331 검사와 sh 없는 Makefile, S331과 S332의 Windows 수정, Windows에서 program의 온전한 마지막 출력, elevated administrator의 private folder owner, PowerShell에서의 Windows 검사.
- S332-7: CI와 release는 Windows step을 Git for Windows의 bash 대신 PowerShell에서 실행하므로 plain Windows를 검사한다.
- S332-6: Windows에서 elevated administrator가 만든 folder도 private가 된다: private로 만들 때 user를 owner로도 만든다.
- S332-1: Windows에서 program의 마지막 출력이 64 KiB를 넘어도 session의 끝 전에 session에 온전히 닿는다.
- S331: 0.0.56 release run의 검사가 세 runner에서 통과한다: 모든 test target이 Windows에서 compile되고, Windows가 가진 계약의 test는 Windows 형태를, POSIX program이 필요한 test는 이유를 적은 Unix gate를 가진다. CI의 zsh completion step은 compaudit의 답과 무관하게 옳으며, 이 step은 step이 pipefail로 돌자 실패했었다. Makefile은 sh 없는 Windows에서 cmd.exe로 돈다. service는 `messages.register`와 `open`에서 Windows의 absolute path를 받고, Windows에서 등록된 folder의 message와 제거를 보며, 자기 log folder의 line마다 policy watch를 깨우지 않고, Windows에서 file을 POSIX semantics로 replace하므로 replace되는 file의 reader가 shell integration install을 막지 않는다. 검증: 0.0.56 release run과 sh 없는 그 Makefile의 Red, Windows에서 sh 없는 recipe의 Green. lead의 test 실행과 CI는 실행을 기다린다.
- S330: 버전이 0.0.56이므로 release run은 0.0.55 이후의 작업을 게시한다: sidecar의 Windows x86_64 build(S329), 그 private file, PTY, named pipe service, section frame과 release run의 windows-x64 artifact다.
- S329-5: CI와 release run에 windows-x64 runner가 더해지고, windows-x64 release는 executable을 `<path>.exe`로 담으며, Makefile, node test, recovery 검사가 Windows에서 돈다. 검증: workflow test의 Red(`ci.yml must run on darwin-arm64, linux-x64 and windows-x64 runners`), 그 뒤 Windows에서 workflow test와 build, recipe, event, stand-in node test의 Green. 다른 node test와 CI는 실행을 기다린다.
- S329-4: Windows에서 frame을 GDI와 Uniscribe로 width × 4 × height byte를 page 크기로 올림한 paging file 기반 section에 그리고, inline image를 Windows Imaging Component로 decode하며, system fixed-pitch font는 Consolas이고, image envelope은 section의 handle을 `{"kind":"section","handle":<value>}`로 가리킨다. 검증: frame도 font도 만들지 않던 S329-1 frame의 Red, Windows에서 frame test 42 중 42와 library의 frame test의 Green.
- S329-3: Windows 에서 persistent service 는 named pipe `\\.\pipe\soksak-service-<executable-name>-<pid>` 에서 listen 한다. 이 pipe 는 그 user 만 열 수 있고, remote client 를 거부하며, 두 번째 서비스가 그 이름을 가질 수 없다. 서비스는 console control event 에서 멈춘다. 검증: `not implemented on windows` 응답의 Red, Windows 에서 library test 118 중 118 의 Green.
- S329-2: Windows 에서 private file 과 service lock, file watch, locale, process 시작, process watch, stall dump, PTY session 이 동작한다. Session 은 close 가 끝내는 job object 와 함께 pseudoconsole 에서 돌고, program 의 마지막 출력은 그 끝 뒤에 읽힌다. 검증: `not implemented on windows` 응답의 Red, Windows 에서 `platform::windows` 23 중 23 의 Green.
- S329-1: workspace가 Windows에서 build된다. account, file, clock, service transport, PTY의 Unix code는 `vt-core/src/platform/unix/`에 있고, Windows는 account와 system module을 가지며, 다른 Windows module은 `not implemented on windows`로 답한다. 검증: Windows에서 windows-x64용 `cargo check`의 Green. macOS와 Linux는 실행을 기다린다.
- S328: 창이 가려지거나 숨었다가 다시 그리는 region은 화면이 마지막 frame 뒤로 바뀌지 않았어도, 그리고 전송 중인 frame의 답 뒤에 현재 화면을 한 번 그리므로, idle 터미널의 `sok capture --covered`가 끝없이 기다리지 않고 region이 새 frame을 보이는 것을 본다(core F1960).
- S327: version은 0.0.55이며 release run이 0.0.54 이후의 작업을 게시한다. image 없는 surface의 program state와 activity(S306, S312, S313), owned session의 화면 watch(S310), owned session `read`의 행별 cell(S324), attach된 surface가 session과 공유하는 program status(S321), 요청에 답하는 `screen.read`(S309), shell 설정 옆의 program open(S307), 실행 중인 session의 hidden open(S304), session의 window에서 여는 주소(S305), root 없는 message의 거부(S320), setuid program이 있는 group의 member 읽기(S225), idle event writer, stall watch, timer 이유, scroll read tick(S308, S311, S314, S317), 시작 때 설치하는 stop handler(S322)다.
- S324: owned session의 `read`는 `{from, rows, cells, cursor}`로 응답한다. `cells`는 보이는 각 행을 `dim`과 다른 속성을 가진 cell로 `screen.rows`의 행과 같은 형태로 주므로, owner는 빈 입력 줄의 dim 텍스트를 입력한 텍스트와 구별한다. 범위 read는 그대로이다.
- S323: main push는 검사만 실행한다. 사람이 `gh workflow run release.yml -R soksak-app/sidecar-vt --ref main`으로 release를 시작한다.
- S322: 서비스는 SIGTERM과 SIGINT의 handler를 start record보다 먼저 설치하므로, 설정 중의 stop 요청도 정리 경로를 거쳐 서비스를 끝낸다. 서비스는 stop과 end를 기록하고 endpoint와 socket 폴더를 지우며 event를 flush한다. 종료 때의 flush는 writer의 응답이나 끝을 시간 한도 없이 기다린다.
- S321: attach된 owned session surface는 `program.status.read`에 자신이 보여주는 session의 program status로 답하고 그 session의 `program.status` event를 받는다. Surface와 session의 feed task는 tracker 하나를 공유하므로, attach 전에 state를 보고한 session도 빈 records를 보이지 않는다.
- S320: root가 없는 메시지는 surface 이름을 적은 오류로 거부되며, 같은 surface id를 가진 다른 root의 session으로 해석되지 않는다. test는 모든 surface 메시지에 root를 보낸다.
- S295: process query test의 대기는 service가 그 줄을 보내지 않으면 10초 안에 기다리던 줄을 밝히며 실패한다.
- S294: process query와 shell state test가 surface 줄에 service가 요구하는 `root`를 보내므로 두 test가 통과하고 `make test`가 통과한다.
- S284: vt workspace가 CI 형식 검사 `cargo fmt --all -- --check`를 통과한다. rustfmt가 여덟 개 test와 source 파일의 줄을 감싸고 끝 쉼표를 추가했다.
- S283: serve_contract의 각 wait는 기다리는 event를 이름으로 갖고, 실패하면 서비스의 마지막 줄들과 도착 시각을 보여 준다.
- S282: `make test`가 diagnostics 기능으로 serve_contract를 실행해, 파일의 진단 test가 검사에서 돈다.
- S281: render metadata 테스트가 폰트 변경의 frame 요청에 host tick으로 답해, 변경의 image를 읽고 diagnostics에서 통과한다.
- S280: 실패한 draw의 serve contract test가 두 조합 메시지에 root를 보내, 테스트가 draw 결함 주입에 도달해 통과한다.
- S279: owned_sessions_test의 close helper가 surface의 root를 보내므로, 닫힌 surface는 session을 분리하고 그 뒤에 attach하는 test가 통과한다.
- S170: tests/stand-ins.test.mjs는 항목마다 이유를 적은 tests/stand-ins.json 보류 목록 밖의 stand-in에서 실패한다. test의 inline program과 crate source는 tracked fixture다.
- S184: 한국어 체크리스트가 영어 체크리스트의 S180, S181, S182 항목을 가진다.
- S225: process group의 member를 `PROC_PIDT_SHORTBSDINFO`로 읽는다. 그래서 member가 setuid program인 group을 읽어도 더는 `EPERM`으로 실패하지 않는다.
- S313: 숨은 탭의 background session처럼 image 없는 표면은 image 없는 open의 각 `program.state` 뒤와 바뀔 때마다 session의 activity 수준을 `{event: "activity", activity}`로 보내므로 core가 숨은 탭의 activity를 가진다(core F1877).
- S312: owned session은 terminal page와 background session의 한 규칙으로 program 상태를 준다. 마지막으로 보낸 상태를 유지하지 않고, `error` record는 `idle`을 주며 상태가 없는 record는 상태 뒤에 `null`을 보낸다(core F1876).
- S309: `screen.read`에 답하는 전체 화면 메시지는 요청의 답으로 그 `cids`를 담고, 인코딩할 수 없는 화면은 `screenFailed`로 답하므로 core의 core.tab.read가 숨은 탭의 화면을 받는다(core F1869).
- S307: `program`을 가진 `open`은 옆의 `shell`을 쓰지 않으므로, 셸 설정을 담은 프로그램 탭의 background open은 `open program and shell are both set`으로 거부되지 않고 그 session을 시작하거나 다시 붙는다(core F1869).
- S306: 숨은 탭의 background session처럼 image가 없는 표면은 image 없는 open 때마다, 그리고 바뀔 때마다 자기 session의 program state 값을 담은 `{event: "program.state", program}`을 보내므로 core가 숨은 탭의 program을 보고한다(core F1869). 검증: `background_program_test`의 Red(`program.state` 없음, 시간 제한), 그다음 Green과 `make test`.
- S302: scroll read와 wheel frame test는 프로그램을 대화형 셸에 입력하는 대신 `/bin/sh -c`로 실행한다. 대화형 셸의 job control은 부하에서 화면에 `sh: child setpgid … Operation not permitted`를 썼다. 프로그램은 mark 전에 raw mode를 켠다. 확인: 병렬 실행 90번 중 4번의 Red, 그다음 90번 모두의 Green과 `make test`.
- S301: version은 0.0.54이며 release run이 S298과 S300을 게시한다.
- S300: deferred owned open은 `start`까지 process를 시작하지 않고, `start`는 open의 `env`로 launch를 실행한다. `sessions`는 `deferred`와 `started`를 나열한다. terminal `open`의 `env`는 프로그램에 닿고, 요청 기록은 각 env 값을 `<secret>`으로 쓴다. 확인: deferred start, env, 기록 test의 Red(`Unknown operation: start`), 그다음 Green과 `make test`.
- S298: session이 끝난 표면은 close까지 actor와 마지막 화면을 지닌다. configure는 `ended: true`인 `state`와 함께 그 화면을 그리고, 프로그램이 필요한 입력은 `sessionEnded`로 답하며, `open`은 `{event: "exit"}`로 답하고, `open {restart: true}`나 `attach`는 같은 표면에서 새 엔진으로 다음 session을 시작하며, reconnect는 거기에 붙어 `exit`를 보내고, close는 끝난 session의 PTY 항목을 닫는다. 확인: `ended_surface_test`와 owned session test 둘의 Red(`surface s1 has no live session: its surface actor has ended`), 그다음 Green과 `make test`.
- S297: version은 0.0.53이며 release run이 S296을 게시한다.
- S296: 사이드카는 alternate screen의 상태를 바꾸는 출력마다, 그리고 페이지의 open, 반복 attach, reconnect마다 이벤트 `alternate`를 보낸다. 영역이 frame을 그리지 않는 동안과 image가 없는 표면에서도 보내므로 `terminal.session`이 엔진이 보이는 화면을 따른다.
- S278: version 0.0.52가 S277의 darwin-arm64와 linux-x64 release 파일로 릴리즈됐다.
- S277-5: workflow의 release test는 GNU make가 directory를 출력하는 `make test` 안에서도 `make -n release`의 command를 읽는다.
- S277-4: program이 끝난 owned session은 child의 reap부터, end 이벤트가 session에 도착하기 전의 시간을 포함해 각 `resize`, `input`, `paste`, `read`, `attach`에 `session <id> is not open`으로 답한다. 그 시간에는 `resize failed: session master is closed` 같은 PTY의 실패로 답했다. 검증: port가 end 이벤트를 붙잡는 test의 Red, 그 다음 그 test, `owned_sessions_test`, `child_reaped`의 PTY test의 Green.
- S277-3: completion directory를 group이 쓸 수 있는 Linux runner에서도 CI run이 zsh test를 통과하고, `image_reattach_test`는 terminal이 다음 row로 넘긴 입력 command를 찾는다.
- S277-2: CI가 macOS와 Linux runner에서 `make test`를 실행하고, release run이 각 runner에서 release file을 build해 둘을 한 tag 아래에 게시하므로 release에 linux-x64 artifact가 있다. 검증: workflow test의 Red(`ci.yml must run on darwin-arm64 and linux-x64 runners`), 그 다음 Green(workflow test 통과).
- S277-1: sidecar가 Linux x86_64에서 build되고 test를 통과한다. frame은 Pango와 Cairo로 sealed memfd에 그려지고 그 descriptor는 `SCM_RIGHTS`로 image envelope와 함께 전달되며, Linux의 locale, process, process watch, file watch, clock module이 그곳에서 macOS module을 대신하고, PTY output은 `EIO`에서 끝난다. 검증: build(오류 168개)와 PTY, strip, font size, process group, start time, socket read test의 Red, 그 다음 Linux에서 workspace test와 clippy의 Green.
- S276: version은 0.0.51이며 release run이 S275를 게시한다.
- S275: service가 쓰는 동안 연결을 닫은 client는 끊긴 연결로 session을 끝내며, 이는 오류 기록이 아니라 `end`와 `cause`를 가진 `sidecar.vt.client_disconnect`로 기록된다(core F1175).
- S274: version은 0.0.50이며 release run이 S273을 게시한다.
- S273: 더 낮은 generation의 drawing state와, 현재 것보다 새롭지도 같지도 않은 configuration은 `staleGeneration`으로 답을 받고 아무것도 바꾸지 않는다. 그래서 page는 빈 채로 남는 region 대신 그 거부를 보여 준다(core F1173).
- S272: version은 0.0.49이며 release run이 S271를 게시한다.
- S271: Reconnect가 이전 client의 image 상태와 함께 요청 image도 놓고 surface를 headless로 남긴다. 그래서 application 재시작 뒤 숨은 tab의 background session이 `imageAttached`로 거부되지 않고 surface를 연다(core F1161).
- S270: version은 0.0.48이며 release run이 S269를 게시한다.
- S269: line guard는 삽입 텍스트의 control character를 해당 키로 읽는다(core F1135).
- S268: 버전은 0.0.47이며, release run이 S267을 게시한다.
- S267: `sessions` 응답은 각 owned session의 `params`를 나열하고, program이나 shell을 지정하지 않은 open은 login shell을 시작한다.
- S266: 버전이 0.0.46이므로 release run이 tag v0.0.45 뒤의 커밋을 v0.0.46으로 내며, S264, S265를 담는다.
- S265: 바로 보내는 mouse 결과가 앞선 input의 대기 중인 write를 기다리므로 mouse 결과가 input 순서를 지킨다. 검증: move 결과가 down 결과보다 먼저인 S265 test의 Red 후 `serve_contract.rs` mouse test Green.
- S264-1: 한 번도 보지 못한 surface의 drawing 상태가 답 없이 그 surface를 만든다는 것을 명세에 적었고, `a_drawing_state_of_a_surface_that_was_never_seen_creates_the_surface_without_a_reply`가 그 동작을 고정한다. 검증: 테스트 통과.
- S264: session과 함께 actor가 끝난 surface의 drawing 상태는 아무것도 바꾸지 않고, 답하지 않으며, `sidecar.vt.drawing.ended`로 기록된다. host는 session이 끝난 뒤에도 탭의 drawing 상태를 정하기 때문이다. 끝난 surface의 다른 모든 요청은 계속 거부된다. 검증: `a_drawing_state_of_a_surface_whose_session_exited_is_accepted_without_an_error`의 Red(거부가 surface에 닿음), 이어 Green(49개 중 49개).
- S263: surface의 각 input과 paste가 surface, terminal session, cids, owned session과 함께 `sidecar.vt.input_routed`를 쓰고, owned session의 각 attach가 `sidecar.vt.surface_attached`를 쓰므로, view의 input이 들어간 session을 log에서 읽는다. Verification: `the_attach_and_each_input_of_a_surface_record_the_session_that_they_reach`의 Red(`the attach was not recorded`) 뒤 Green.
- S261-2: S261-1의 image reattach 테스트의 각 wait가 screen read 200번 대신 sidecar의 그려진 frame에서 끝난다. CI machine에서는 shell이 그리기 전에 그 200번이 끝났다(`no row of the screen matched within 200 reads`). 검증: S261의 수정을 뺀 Red(`TIMEOUT [60.010s]`), 그 다음 Green(10번 중 10번, load에서 5번 중 5번).
- S262: 버전이 0.0.45이므로 release run이 저장소의 main을 v0.0.45로 낸다. S261의 detach 뒤 configure가 만드는 image mode가 들어 있다.
- S261-1: detach 뒤의 configure가 만드는 image mode를 real engine, real PTY, real shell에서 판정한다. `vt-alacritty/tests/image_reattach_test.rs`가 image를 detach하고 generation 2를 configure한 뒤 shell이 지연 후 한 줄을 출력하게 하고, 그 출력 뒤에 generation 2의 frame을 요구한다. 검증: S261의 `headless = false` 두 줄을 뺀 상태에서 `an_image_configured_after_a_detach_draws_later_shell_output`의 Red(`the shell output after the configure of generation 2 drew no frame: []`), 그 다음 Green.
- S261: detach 뒤에 설정된 image가 surface를 image mode로 되돌리므로 page가 reload된 terminal view가 이후 program 출력을 그린다. 이전에는 두 configure 경로가 `image.detach` 뒤의 surface를 headless로 두어 기록이 `mode="headless" cause="configure"`였고 view는 configure 때만 frame을 보였다. 검증: `an_image_configured_after_a_detach_presents_later_program_output`의 Red(program 출력 뒤 `timeout waiting for an image frame`), 그 다음 Green(`serve_contract` 162개 중 162개, vt-core library test 110개 중 110개).
- S260: 버전이 0.0.44이므로 release run이 저장소의 main을 v0.0.44로 낸다. S259의 owned session 끝의 오류 정리가 들어 있다.
- S259: owner가 끝낸 session은 `session.ended`를 보내지 않으므로 window가 더 이상 `core.session.ended <id>: session <id> is not open`을 기록하지 않는다. actor가 session과 함께 끝난 surface의 close나 retain은 `surface actor closed before <operation>` 대신 닫힘으로 답하고, panic으로 끝난 actor는 여전히 실패로 보고한다. 끝난 surface actor의 거부된 요청 기록은 operation을 밝힌다(`surface request <operation>`). 검증: `a_session_that_its_owner_ended_sends_no_session_ended_event`, `the_close_of_a_surface_whose_session_ended_answers_closed_without_an_error`, `a_refused_request_of_an_ended_surface_actor_records_its_operation`의 Red, 이어 Green(`owned_sessions_test` 47개 중 47개, vt-core 테스트, clippy, fmt, `sok-check events`).
- S258: 버전이 0.0.43이므로 release run이 저장소의 main을 v0.0.43으로 낸다. S257-1의 끝난 surface actor 요청 거부가 들어 있다.
- S257-1: surface actor가 끝난 surface의 요청, 예를 들어 `end` 뒤 owned session에 attach한 tab의 요청은 그 surface에 `surface <id> has no live session: its surface actor has ended`로 답하고 연결은 유지된다. 이전에는 input loop가 연결 전체를 끝내서 그 연결의 다른 모든 surface가 sidecar를 잃었다. input loop가 surface actor로 보내는 모든 send는 이를 적용하는 `RequestSender::send`를 거친다. 검증: `a_request_of_a_surface_whose_session_ended_is_refused_and_the_connection_stays`의 Red(`the service closed its output`), 이어 Green(`owned_sessions_test` 44개 중 44개, clippy, fmt, `sok-check events`).
- S256: 버전이 0.0.42이므로 release run이 저장소의 main을 v0.0.42로 낸다. S255-1의 scroll read 테스트가 들어 있다.
- S255-1: less의 scroll read 테스트가 각 step의 tick을 program이 그 step에서 그린 뒤에만 보낸다. window가 display frame마다 보내는 것과 같아서, read가 `make test`의 부하에서도 less의 다시 그리기에서 settle한다. 이전에는 테스트가 각 frame request에 즉시 답해서, 세 번 중 한 번 6개 quiet tick이 less가 그리기 전에 step을 끝냈고 read가 `line 0051` 대신 `line 0001`을 답했다. 검증: tick을 즉시 보낸 `a_scroll_read_paced_by_the_draws_reads_a_program_that_draws_late`의 Red(`drawn` 대신 `ready`), 그 뒤 Green(그 테스트와 less 테스트 각각 10번 중 10번).
- S254: 버전이 0.0.41이므로 release run이 저장소의 main을 v0.0.41로 낸다. S252-1의 보이는 session 반복 attach 응답이 들어 있다.
- S253-1: owned session task가 버리는 각 send와 process query가 버리는 conversion error가 `default:` comment로 이유를 적으므로 `sok-check events`가 통과한다. 이전에는 8개 finding으로 실패했다. 검증: `sok-check events`의 Red(8개 finding), 그 뒤 Green(45개 source).
- S252-1: 같은 owned session을 이미 보이는 surface의 attach가 `{session, attached: true}`로 응답하고 아무것도 바꾸지 않는다. 그래서 service가 남긴 surface에서 view가 다시 시작하거나 session 시작을 두 번 실행한 tab이 session을 보인다. 이전에는 sidecar가 `surface already holds a session`으로 거부해 tab이 빈 채로 남았다. 다른 session의 attach는 계속 거부한다. 검증: `a_repeated_attach_of_the_shown_session_answers_it_as_attached`의 Red, 이어서 Green(`owned_sessions_test` 43개 중 43개).
- S251-2: 버전이 0.0.40이므로 release run이 저장소의 main을 v0.0.40으로 낸다. S251-1의 `sessions` 항목별 program state가 들어 있다.
- S251-1: `sessions` 응답의 각 항목은 session의 마지막 `session.program` 이벤트의 상태인 `idle`, `working`, `blocked` 또는 보낸 이벤트가 없으면 `null`인 `program`을 적는다. 그래서 다시 시작한 application이 idle session을 그 상태와 함께 adopt한다. 이전에는 변화만 보고하는 program 때문에 adopt한 session에 상태가 없었다. 검증: `sessions_lists_the_last_program_state_of_an_owned_session`과 `sessions` 나열 사례의 Red, 그 뒤 Green(`owned_sessions_test` 41개 중 41개, clippy와 fmt).
- S249-2: 버전이 0.0.39이므로 release run이 저장소의 main을 v0.0.39로 낸다. S249-1의 attach 때 owned session 화면과 S250-1의 read 첫 행 line이 들어 있다.
- S250-1: 범위 없는 owned session의 `read`는 `{from, rows, cursor}`로 응답한다. `from`은 범위 read의 번호로 센 첫 행의 absolute line number이므로, owner는 찾은 행 아래의 행이 화면을 떠난 뒤 읽는다. 검증: `read_without_a_range_answers_the_absolute_line_of_its_first_row`의 Red(`from` 없음), 그 뒤 Green(`owned_sessions_test` 40개 중 40개).
- S249-1: owned session에 연결하는 tab은 마지막 1 MiB 출력 버퍼의 재생 대신 session engine의 화면, 즉 retained primary rows, active alternate screen, cursor, mode를 그리는 byte를 받는다. 그래서 이후 출력 전에 `read`가 답하는 행을 보인다. 이전에는 화면을 그린 뒤 window title처럼 1 MiB보다 많이 쓴 session이 앞부분이 버려진 버퍼를 재생했고, tab은 이후 출력까지 빈 화면이나 잘린 sequence의 텍스트를 보였다. 검증: `an_attached_surface_shows_the_screen_of_the_session_before_new_output`의 Red, 그 뒤 Green(`owned_sessions_test` 39개 중 39개).
- S248-5: 맞지 않는 read `count`의 변환은 뒤따르는 오류가 이를 거부한다고 밝히므로, S248-1의 read 범위가 `sok-check events`를 통과한다. 0.0.38의 release run은 이 검사에서 실패했고 tag를 만들지 않았다. 검증: `sok-check events`가 통과하고 `owned_sessions_test`가 38개 중 38개 통과한다.
- S248-4: 버전이 0.0.38이므로 release run이 저장소의 main을 v0.0.38로 낸다. S248-1부터 S248-3까지의 owned session read 범위, 격자, plugin이 들어 있다.
- S248-3: owned session의 `open`은 비어 있지 않은 문자열 `plugin`을 요구하고 `sessions` 응답의 각 항목이 이를 밝힌다. 그래서 다시 시작한 core는 adopt한 session의 sidecar를 owner surface의 plugin이 아니라 session을 연 plugin으로 찾는다. 검증: `open_refuses_a_body_without_a_plugin`과 `sessions` 나열 사례의 Red, 그 뒤 Green(38개 중 38개, clippy와 fmt).
- S248-2: owned session의 engine은 PTY의 격자를 가진다. attach는 surface의 cell metrics로 격자를 계산하고, 연결된 surface의 모든 PTY resize가 session의 engine도 resize하므로 `read`는 program이 그린 자리의 행을 답한다. 이전에는 작은 font의 surface가 PTY를 자기 격자로 정하는 동안 session의 engine은 기본 font의 격자를 유지했고, 120열의 행이 50, 50, 20열의 행으로 읽혔다. 검증: `a_session_resized_through_a_surface_of_another_font_reads_the_rows_that_its_program_drew`의 Red, 그 뒤 Green(37개 중 37개).
- S248-1: `from`과 `count`를 가진 owned session의 `read`는 `screen.read`의 absolute line number로 센 primary screen의 retained rows 텍스트 `{from, count, rows}`로 응답한다. from 없는 count, count 없는 from, 1부터 200 밖의 count, retained rows 밖의 범위는 명시적인 오류로 거부한다. 이전에는 sidecar가 두 member를 무시하고 viewport로 응답했다. 검증: 새 read 사례 두 개의 Red(viewport 응답), 그 뒤 Green(`owned_sessions_test` 36개 중 36개).
- S247-2: 버전이 0.0.37이므로 release run이 저장소의 main을 v0.0.37로 낸다. S247-1의 `sessions` 응답과 고유한 session 식별자가 들어 있다.
- S247-1: service가 `{operation: "sessions", request}`에 열린 owned session마다 `{session, surface, root, creation, size}`로 응답하므로, 다시 시작한 application이 service가 유지한 session을 adopt한다. session 식별자는 무작위 version 4 UUID를 쓴 `owned-<uuid>`이므로, 새 service process가 이전 service process의 session 식별자를 갖지 않는다. 검증: `owned_sessions_test.rs`의 새 사례 세 개의 Red, 34개 중 34개 Green, clippy와 `sok-check events`.
- S246-2: 버전이 0.0.36이므로 release run이 저장소의 main을 v0.0.36으로 낸다. S246-1의 owned session 응답을 담는다.
- S246-1: 연결된 surface가 없는 동안 owned session의 engine이 program의 query에 byte 순서대로 응답하고, 연결된 surface는 재생한 버퍼를 응답 없이 보인다. Claude Code 2.1.330처럼 `OSC 7501;?`의 응답을 받은 뒤에만 OSC 7501을 보고하는 program이 이제 보고하고, owner는 `session.program`을 받는다. 검증: `an_owned_session_answers_the_status_query_before_the_device_attributes`(5초 안에 이벤트 없음)와 `an_attached_surface_does_not_answer_the_queries_of_the_replay`(재생에 응답하면 응답 1개 대신 2개)의 Red, 이어서 Green(`owned_sessions_test` 31개 중 31개).
- S245-2: 버전이 0.0.35이므로 release run이 저장소의 main을 v0.0.35로 낸다. S245-1의 guard shell 줄 판단을 담는다.
- S245-1: guard는 shell 줄의 입력만 판단한다. session이 shell을 시작했고, 그 OSC 133 terminal state가 `running`이 아니며, 대체 화면과 application keypad mode가 설정되지 않은 경우다(`guard::follows_shell_line`). owned session과 표면에 모두 적용된다. main screen에서 질문하는 agent CLI처럼 session이 시작한 program은 이제 `untracked` 거부 없이 화살표 key와 return을 받는다. 검증: 새 `owned_sessions_test` 사례 3개의 Red(`untracked`로 거부), 이어서 Green(29개 중 29개, `serve_contract` 161개 중 161개, `guard_test` 33개 중 33개).
- S244-3: 버전이 0.0.34이므로 release run이 저장소의 main을 v0.0.34로 낸다. S244의 owned session input, paste, read와 session.program을 담는다. tag와 push는 이 변경이 하지 않는다.
- S244-2: sidecar가 owned session의 records 상태가 바뀔 때마다 owner에게 `session.program`(`idle`, `working`, `blocked`)을 보낸다. 상태는 program의 OSC 7501 record와 notification에서 tab session과 같은 방식으로 얻고, 그런 상태를 주지 않는 session은 이벤트를 보내지 않는다. 검증: `the_program_state_of_an_owned_session_goes_to_its_owner`의 Red(5초 안에 이벤트 없음), 이어서 Green(26개 중 26개 통과).
- S244-1: sidecar가 owned session의 `input`, `paste`, `read`에 응답한다. `input`과 `paste`는 text를 표면 입력의 guard로 판단한 뒤 program에 쓰고, `read`는 `{rows, cursor}`로 응답한다. 검증: `owned_sessions_test`의 새 사례 Red(5개 실패), 이어서 Green(25개 중 25개 통과).
- S243: owned session 코드가 `sok-check events` 검사를 통과한다. 사양이 정한 이유를 `params`의 기본값에 적고, `size` 에코는 기본값 대신 명시적 오류를 낸다. 0.0.33 release가 이 검사에서 실패해 tag가 만들어지지 않았다. 검증: `make test` 종료 코드 0, `owned_sessions_test` 20/20 통과.
- S242: 버전이 0.0.33이므로 release run이 저장소의 main을 v0.0.33으로 낸다. S241의 owned session 동작, attach 요청, session.ended 이벤트를 담는다.
- S241-4: owned session의 shell 또는 program이 끝나면 sidecar가 owner의 연결로 owner surface에 `session.ended` 이벤트(reason `ended`)를 보낸다. 검증: `the_end_of_the_shell_sends_the_session_ended_event_to_the_owner`의 Red(시간 초과), 이어서 Green(20/20; crate 전체 suite 761개 중 760개 통과, 실패는 병렬에서만 나는 `engine_flood_test` case로 86587c4에서도 실패한다).
- S241-3: sidecar가 `{operation: "attach", session}`으로 surface를 열린 owned session에 연결한다. session 버퍼가 surface에 재생되고, 입력은 session으로 가며, owner의 크기가 연결된 격자에 적용되고, view 종료는 연결을 끊으며, 두 번째 attach는 거부되고, shell 종료는 session을 열어 두는 대신 끝낸다. 검증: `vt-alacritty/tests/owned_sessions_test.rs`의 Red(19개 중 7개 실패), 이어서 Green(19/19와 crate test; `engine_flood_test`는 할당을 세므로 병렬 thread에서 단독으로 실패한다, 검증 기록 참고).
- S241-2: sidecar가 owned session의 `open`(크기 포함), `resize`, `end`에 응답한다. session은 owner의 PTY이며, 자체 engine이 그 출력을 받고, `open`과 `end`는 멱등이며, 격자는 기본 font의 device metrics에서 나온다. 검증: `vt-alacritty/tests/owned_sessions_test.rs`의 Red(12개 중 8개 실패), 이어서 Green(12/12, unit test 5개, `serve_contract` 161/161, clippy와 fmt).
- S241-1: sidecar의 owned session 동작을 명세에 적었다(`docs/spec/vt-core.ko.md`): owned session `open`을 고르는 body, cell 크기 변환, 응답 body, 거부, `open`과 `end`의 멱등성. 검증: 문서 검토만 했다.
- S240: 버전이 0.0.32이므로 release run이 저장소의 main을 v0.0.32로 낸다. v0.0.31와 같은 source를 담는다.
- S239: 버전이 0.0.31이므로 release run이 tag v0.0.30 뒤의 커밋을 v0.0.31로 낸다. S238(`messages.notice`)과 S223의 process list 행을 담는다.
- S223: release 행이 완료되었다. release v0.0.30 이 S222 와 S224 의 process list 를 담는다.
- S238: `messages.notice`가 받는 surface의 완료 notice를 보낸 쪽 folder에 `<surface>.notice-<answers>.txt`로 쓴다. Text는 core [completion notice](https://github.com/soksak-app/core/blob/main/docs/spec/messaging.md#completion-notice)의 것이며, message의 쓰기 규칙을 따른다. 잘못된 parameter, 보낸 쪽 folder가 없는 경우, 등록되지 않은 surface는 파일 없이 거부한다. 영수증 file은 받는 folder의 일반 message로 읽히므로 sidecar 변경이 필요 없다. 검증: `vt-core/tests/serve_contract.rs`의 `messages_notice_*` 계약 test에서 Red 뒤 Green.
- S237: version은 0.0.30이고 kit pin은 kit release 0.0.16이므로, tag v0.0.29 이후의 commit을 release run이 v0.0.30으로 게시한다.
- S236: pre-push hook이 돌리는 `make check-push`가 `cargo fmt --all --check`를 돌리므로, format되지 않은 Rust source의 push는 main에 닿기 전에 거부된다. 검증: `tests/make-targets.test.mjs`의 `make check-push` test의 Red와 format되지 않은 줄을 둔 commit에서 통과한 `make check-push`, 그 뒤 test의 Green, 그 commit에서 실패한 `make check-push`, 되돌린 뒤 통과한 `make check-push`.
- S235: `soksak-sidecar-vt-core`의 lib test target이 빌드된다. lifecycle test session이 `surface_process: None`을 명시한다. 이 child는 어떤 surface에도 속하지 않기 때문이다.
- S234: live session이 있는 상주 service는 client가 떠난 뒤 `shutdown`으로 끝난다. 연결은 session의 monitor를 기다리지 않고, 끝난 연결의 sender는 session이 보관하지 않는다(core [service transport](https://github.com/soksak-app/core/blob/main/docs/spec/persistent-services.md#service-transport)).
- S233: `open_program_test`는 session 디렉터리가 없는 상대 프로그램을 다룬다. service는 자신의 `HOME`을 가진 child 프로세스로 실행되고, 프로그램은 그 home 폴더에서 찾는다.
- S233: `open` 요청이 `program`과 `args`를 받는다. `program`이 있는 세션은 그 프로그램을 인자와 함께 셸 없이 시작하고, 구분자가 있는 상대 경로는 세션 디렉터리에서, 구분자가 없는 이름은 PATH에서 찾으며, 잘못된 값과 없는 프로그램은 명시적 오류로 실패한다(`docs/spec/vt-core.md#terminal-session-start`). 검증: 바뀌지 않은 사이드카에서 `open_program_test`의 Red(open이 `open requires a shell`로 답함), 그 뒤 `open_program_test`, `pty_lifecycle`, clippy의 Green.
- S232: sidecar가 core [process identity](https://github.com/soksak-app/core/blob/main/docs/spec/sidecars.md#process-identity)의 process query에 답한다. 서비스는 각 세션 shell의 surface와 시작 시각을 기록하고, `{process, request, surface, started}`나 surface `null`로 답하며, `sidecar.json`은 `processes`를 선언한다(`docs/spec/vt-core.md#process-queries`). 검증: 바뀌지 않은 sidecar에서 `process_query_test`의 Red(세션 process의 query에 답 없음), 그 뒤 `process_query_test`와 `pty_lifecycle`의 Green.
- S231: process의 argument 개수와 OSC 7501 record의 progress를 error를 버리지 않고 읽으므로 `sok-check events`가 통과한다. S227 항목은 그 변경 밖의 finding 하나를 적었지만, check는 S227이 더한 `vt-core/src/program_status.rs:275`에서 두 번째 finding을 보고했다. 검증: 두 finding이 있는 `sok-check events`의 Red, 그 뒤 check, `program_status_test`, `process_list_test`, `serve_contract`의 process list test, clippy의 Green.
- S229: 기다리는 `messages.wait`는 요청 단계 `event`에 있으며, 진행 중인 요청의 watch는 그 단계를 기록하지 않으므로, 10초보다 긴 wait는 `request_waiting`을 쓰지 않는다(`docs/spec/vt-core.md`).
- S230: `exited` 뒤의 `idle` 상태가 다음 `running`까지 그 command의 exit code를 지닌다(core [change event](https://github.com/soksak-app/core/blob/main/docs/spec/terminal-state.md#change-event)). 그래서 `shell.state.read`는 실패한 command 뒤에 attach하는 page에 그 실패를 준다. core의 공유 case를 다시 복사했다. 검증: 바뀌지 않은 tracker에서 `shell_state_test`의 Red(`D;0` 뒤 `idle`의 exit code `null`), 그 뒤 `shell_state_test`, `program_status_test`, `engine_test`의 Green.
- S227: sidecar가 core [program status](https://github.com/soksak-app/core/blob/main/docs/spec/terminal-state.md#program-status)의 program status를 보고한다. engine은 OSC 7501 report를 `vt-core/src/program_status.rs`의 `parse_report`로 읽고, 잘못된 각 부분을 `sequence.rejected`로 거부하며, query `OSC 7501 ; ?`에 같은 byte와 query의 terminator로 뒤따르는 `CSI c`의 답보다 먼저 답한다. OSC 777 `notify`는 notification이고, OSC 9;4는 notification이 아닌 event `progress`이며, full reset은 engine event `FullReset`이다. session의 tracker는 record와, surface가 keyboard focus를 갖지 않은 동안 온 notification이나 bell의 notice를 지니고, OSC 133 mark, focus, 사람의 typing, full reset, session의 끝에 그것들을 끝내며, 각 변화를 surface event `program.status`와 log event `sidecar.vt.program.status`, `sidecar.vt.program.status.evicted`로 준다. `program.status.read`는 `program.status.current`로 답한다. 검증: program status가 없는 engine과 service에서 Red(`program_status_test`: 공유 case의 차이 128개, 답 없는 query, PTY의 실제 program에서 `unsupported OSC selector 7501`), 그 뒤 `program_status_test`, `engine_test`, `shell_state_test`, `serve_events`와 surface의 다른 service test(191개)의 Green, `cargo clippy -D warnings`, `protocol-inventory.test.mjs`. `sok-check events`는 `vt-core/src/platform/darwin/process_info.rs:106`과 이 변경의 `vt-core/src/program_status.rs:275`에서 finding 두 개를 보고했고, S231이 그것들을 없앤다.
- S226: viewport 경로의 `scroll` 과 `viewport` 요청은 즉시 그리지 않고 frame 요청의 tick 에 그리므로, 두 display frame 사이의 wheel event 는 frame 하나를 그리고 한 줄도 옮기지 않는 요청은 아무것도 그리지 않는다(`docs/spec/vt-core.md#frame-requests`).
- S221: engine 은 tag `alacritty_terminal_v0.26.0-soksak.2` 의 `alacritty_terminal` fork 가 부르는 listener 호출(`alt_screen_line_leaving`, `alt_screen_entering`, `alt_screen_leaving`, `docs/spec/vt-core.md#kept-rows-of-the-alternate-screen`)에서 alternate screen 의 위를 떠나는 행을 보존한다. alternate grid 는 history 를 두지 않으며, alternate screen 에서 입력의 slice 마다 주던 history 한도, `keep_alternate_rows`, `CSI ? 1049 h/l` 과 full reset 에서 입력을 나누는 일을 지운다. Red: tag `alacritty_terminal_v0.26.0-soksak.1` 에서 listener 가 compile 되지 않았다. Green: package 의 test 217 개가 바뀌지 않고 통과한다.
- S224: process list 가 `top` 같은 terminal 의 setuid program 을 member 로 이름한다. member 를 사용자를 검사하지 않는 `PROC_PIDT_SHORTBSDINFO` 로 읽고, 그 process 의 거절된 읽기는 실패한 list 대신 그 entry 의 `error` 다.
- S222: sidecar 가 core `docs/spec/process-list.md` 의 terminal 의 process list 를 보낸다. 이벤트 `processes {foreground, background}` 가 foreground program 과 background job 을 이름하며, 각각 `{group, pid, command, arguments, cwd, started}` 이고 job 은 `state` 를 가진다. 각 출력 뒤와 job 의 각 끝, 실행, signal 에 보내고, 실패한 읽기에는 `processes {error}` 를 한 번 보낸다. `process.list` 는 같은 list 로 답한다. 이벤트 `foreground` 는 없어졌다.
- S220: prompt 에서의 크기 변경은 prompt 행을 되돌려 놓은 뒤 cursor 를 많아야 마지막 열인 자기 열로 되돌린다(core [prompt region](https://github.com/soksak-app/core/blob/main/docs/spec/terminal-state.md#prompt-region)). 전에는 divider drag 의 각 크기 변경 뒤 바로 표시되는 화면이 zsh 가 다시 그릴 때까지 prompt 의 첫 칸 위의 cursor 를 보였다.
- S216: `vt-alacritty/tests/wheel_routes_test.rs` 가 core [wheel input](https://github.com/soksak-app/core/blob/main/docs/spec/terminal-read.md#wheel-input) 의 wheel route 공유 case 를 실제 engine, service 의 wheel route, 실제 PTY, 실제 program 으로 실행한다. 바뀌지 않은 sidecar 에서 두 test 가 통과한다.
- S209: engine 이 답하는 OSC 질의(OSC 5, 17, 19)의 답이 같은 출력에서 그 앞의 질의의 답 뒤에 오고, 그런 OSC 의 다른 이벤트도 그 앞의 출력의 이벤트 뒤에 온다. engine 은 OSC 에 대해 행동하기 전에 OSC 의 끝까지의 출력을 library 에 넘긴다.
- S215: alternate screen 의 resize 가 더 이상 이전 render 의 행을 되돌리지 않는다. alternate grid 는 engine 이 출력의 slice 를 읽는 동안에만 history 한도를 가지므로, 보이든 숨었든 `alacritty_terminal` 처럼 작은 높이는 행을 잘라내고 큰 높이는 빈 행을 더한다. S208 이 scroll 없는 slice 뒤에 grid 에 남긴 한도가 잘린 행을 full-screen program 의 화면으로 되돌렸다.
- S213: `make measure-program-redraw` 가 읽는 thread 대신 `poll` 로 PTY 의 출력을 기다리고, quit key 뒤에 PTY 를 끝까지 읽어, 측정이 event source 검사를 통과하고 program 이 가득 찬 PTY 에서 막히지 않는다.
- S214: scroll 읽기의 각 답이 자기 요청에 답하고 그 `cids` 를 담는다. tick 에서의 답과 읽기를 끝내는 오류는 그것을 끝낸 명령의 sink 로 갔다. `scrollReadInterrupted` 의 이유가 요청을 이름한다: `the input request of the person reached the session during the scroll read`.
- S218: module `handoff`(`vt-core/src/handoff.rs`)가 core [hand off record](https://github.com/soksak-app/core/blob/main/docs/spec/messaging.md#hand-off-record) 의 hand-off record `<task>.handoff.json` 을 현재 attempt 하나와 함께 읽고 쓰며, 이전 attempt 의 변경을 `stale-attempt` 로 거부한다.
- S217: `messages.register` 가 없는 folder 를 없는 상위 folder 와 함께 만들고, 실패한 만들기를 `folder-create-failed` 로 거부한다(core [folder of a terminal](https://github.com/soksak-app/core/blob/main/docs/spec/messaging.md#folder-of-a-terminal)).
- S208-2: `screen.read {screen: "primary", from, count}` 가 alternate screen 이 활성일 때도 tag `alacritty_terminal_v0.26.0-soksak.1` 의 `alacritty_terminal` 0.26.0 fork 의 `Term::inactive_grid` 로 primary screen 과 그 history 를 읽는다. core [primary rows](https://github.com/soksak-app/core/blob/main/docs/spec/terminal-read.md#primary-rows) 가 정하는 대로다. crates.io release 에는 보이지 않는 grid 의 accessor 가 없다. Red: core `docs/spec/cases/terminal-read/primary-rows.json` 의 공유 case 가 primary 행의 거절로 실패했다. Green: 실제 engine 으로 통과한다.
- S212: region 의 각 drawing 상태가 surface 의 frame 요청을 끝내므로, region 이 다시 그린 뒤의 변경이 자기 frame 을 요청한다. 전에는 region 이 그리지 않는 동안 host 가 받아들인 요청 때문에 surface 의 뒤의 모든 변경이 다음 크기 변경까지 입력 없이는 그려지지 않았다.
- S208-3: `screen.scroll.read {by, quiet}` 가 wheel 경로로 program 을 scroll 하고, 동기 update 가 마지막 출력을 끝내거나 출력 없이 `quiet` 개의 tick 이 올 때까지 읽기 frame 요청의 tick 으로 기다리고, 읽고, 되돌려 scroll 하여 `restored` 를 담은 `screen.scroll` 로 답해, 전체 화면 program 이 그린 적 없는 글을 읽는다(core [program scroll](https://github.com/soksak-app/core/blob/main/docs/spec/terminal-read.md#program-scroll)). 사람의 입력은 읽기를 `scrollReadInterrupted` 로 끝낸다.
- S211: `make measure-program-redraw` 가 실제 PTY 에서 `less`, `vim`, `htop` 의 cursor key 50 개 scroll 에서 첫 출력까지의 시간과 redraw 하나의 출력 사이의 가장 큰 간격을 부하 없이와 processor 마다 `yes` process 하나의 부하로, millisecond 와 각 screen 의 refresh rate 의 display frame 으로 잰다. 가장 큰 결과는 5.4 ms(부하의 `htop`)이며 120 Hz 의 display frame 하나이다.
- S208-1: `view` 이벤트가 `scrollback.dropped` 와 `alternate {active, history, dropped}` 를 담고, session 의 각 출력 뒤에 사이드카가 PTY 의 foreground process group 의 leader 의 `{pid, command, cwd}` 가 바뀌면 이벤트 `foreground` 를 보낸다. core [session state](https://github.com/soksak-app/core/blob/main/docs/spec/terminal-read.md#session-state) 의 session 상태 member 다.
- S208: engine 이 scroll 로 alternate screen 의 위를 떠나는 행을 보존하고 core `docs/spec/terminal-read.md` 가 정하는 대로 `screen.read {screen: "alternate", from, count}` 로 읽는다. history 한도만큼까지 보존하고, 버릴 때마다 `buffer: "alternate rows"` 의 `sidecar.vt.buffer_dropped` 기록을 쓰며, program 이 screen 을 떠난 뒤에도 남기고 다음 진입에서 지운다. 범위 읽기에서 `screen` 은 필수이고, alternate screen 이 활성이면 `primary` 는 거절된다. Red: `terminal_read_test` 가 바뀌지 않은 engine 에서 compile 되지 않았다. Green: 공유 case 여섯 개가 실제 engine 으로 통과한다.
- S207: catalog test가 catalog가 `sidecar.vt.file.changed`의 `seq`에 쓰는 JSON Schema type `integer`를 받아들인다. 전에는 맞는 catalog에서 실패했다.
- S206: 주석 언어 check가 `.bash`와 `.zsh` 파일을 bash grammar로 읽고, `vt-core/src/shell-integration/bash-integration.bash`의 주석은 영어다.
- S204: 프롬프트에서의 크기 변경은 core [prompt region](https://github.com/soksak-app/core/blob/main/docs/spec/terminal-state.md#prompt-region)이 정한 대로 프롬프트를 재배치에서 뺀다: 엔진은 `A`와 `P`(종류 `i`, `c`, `s`)의 행을 절대 행으로 기록하고, 재배치 전에 가장 가까운 기록 행부터의 영역을 복사하고 지우며, 재배치 뒤 이전과 같은 만큼 커서 위에 새 너비에서 잘라 되돌려 놓는다. 화면 위의 프롬프트 시작이나 영역은 `terminal resize:` 오류다. 엔진은 종류를 가진 `P`를 `prompt.start`로 받아들인다. zsh 통합은 `PS1`에 `P;k=i`와 `B`를, `PS2`에 `P;k=s`와 `B`를 더하고, bash 통합은 `PS1`의 각 줄바꿈 뒤에 `P;k=s`를 더한다. 둘 다 명령에는 시작 파일의 프롬프트를 되돌린다. core의 공유 case는 `vt-alacritty/tests/prompt_region_test.rs`에서 실행된다.
- S197-1: surface는 변경을 frame 요청 `{"image":{"want":{"name","generation"}}}`의 답인 tick에 그린다. 요청은 기다리는 요청이 없을 때 한 번 보내며, 변경이 없는 surface는 요청을 보내지 않는다. 입력 뒤 200 ms 안의 변경은 바로 그린다. 고정 33 ms frame clock은 제거되었다. cursor 깜빡임은 고정 50 ms 간격의 단계 대신, 그 변경의 timer로 cursor 설정의 깜빡임 간격의 다음 배수에 그린다([frame requests](docs/spec/vt-core.ko.md#frame-requests)). 검증: `output_without_input_is_drawn_at_the_tick_of_its_frame_request`, `the_cursor_blinks_at_the_interval_of_its_setting`, `the_next_blink_change_is_the_next_step_of_the_interval_of_the_setting`은 변경 전에 실패하고 변경 뒤에 통과한다.
- S202: panic으로 끝난 persistent service의 surface task는 direct service가 쓰는 감시 함수를 통해 그 surface의 error event `surface task ended: <message>`와 error record로 보고된다.
- S203: `sok-check events`가 다시 통과한다. messaging의 folder claim이 poison된 lock을 복구한다.
- S200-1: event writer의 각 file은 존재하는 순간부터 `log.open` 줄을 담는다. writer가 그 줄을 새 file에 쓰고 path에 link하므로, reader는 다음 flush 전에 빈 debug file, 회전된 file, 주 file을 더 이상 찾지 않는다.
- S200: `make repeat`는 `make test`의 cargo-nextest runner로 각 test를 자기 process에서 실행하므로, 자기 process의 allocation을 세는 test는 자기 것만 잰다. 이전에는 `cargo test`를 실행했고, 거기서 `engine_flood_test.rs`의 memory test가 실패했다.
- S198: 프롬프트 상태에서 주 화면의 크기가 바뀌면, 셸이 다시 그릴 때까지 이전 너비의 프롬프트 행이 새 너비에서 잘린 채 재배치 없이 화면에 남는다. 크기 변경과 다시 그리기 사이에 표시되는 화면은 더 이상 지워진 프롬프트를 보이지 않는다.
- S196: sidecar가 `messages.register`로 surface의 message folder를 등록하고 crate `notify`로 감시하며, message `<from>.<token>.txt`의 각 변화에 sender `from`과 함께 `file.changed`를, folder가 제거되거나 이름이 바뀌면 `registration.closed`를 보내고, cursor epoch `registration`과 함께 `messages.read`와 `messages.wait`에 답한다(core docs/spec/messaging.md). sender 없는 `.txt` 이름은 `invalid-sender`로, 다른 registration의 cursor는 `epoch-changed`로 거부되며, 임시 이름은 event를 주지 않는다. serve test와 core의 공유 이름 case가 변경하지 않은 sidecar에서 실패했고 이제 통과한다.
- S195: sidecar가 core `docs/spec/terminal-state.md`의 터미널 상태를 보고한다: 어떤 engine에도 의존하지 않는 `vt-core`의 tracker가 OSC 133 mark를 `D`의 exit code와 함께 `idle`, `running`, `exited`로 옮기고, 각 변화는 surface event `shell.state`와 log event `sidecar.vt.shell.state`이며, `shell.state.read`는 `shell.state.current`로 답하고, engine은 exit code가 잘못된 `D`를 거부한다. core의 공유 case가 실제 engine과 실제 session으로 통과하며, 변경하지 않은 sidecar에서 test는 변화 event를 하나도 받지 못했다.
- S193: `scrollback.history`는 활성 화면의 history다. 대체 화면은 history를 보존하지 않고 `{offset: 0, history: 0}`을 보고하며, 주 화면의 history는 모드 1049 해제 때 그대로 돌아온다. engine은 더 이상 대체 grid에 history 한도를 주지 않는다.
- S192: synchronized update 안에서도 engine의 모든 답이 출력의 질의 순서를 지킨다. engine이 update의 출력을 자기 scan 전에 직접 잡고 update가 끝나면 다른 출력과 같이 처리하므로, library와 engine의 답, engine의 erase, update의 이벤트가 그 앞의 출력 뒤에 온다. update의 끝은 모든 행을 센다.
- S190: engine이 DEC private mode 2031의 color scheme notification을 구현한다. `CSI ? 996 n`은 `CSI ? 997 ; 1 n`(dark)이나 `CSI ? 997 ; 2 n`(light)으로 답하고, DECRQM은 mode 2031의 상태로 답하며, program이 mode를 켠 동안 page가 보내는 theme 변경마다 새 theme을 적용한 뒤 report를 쓴다. `CSI ? 2031 l`과 full reset이 mode를 끈다.
- S186: candidate는 0.0.29다.
- S186: v0.0.29가 asset `soksak-sidecar-vt-alacritty-0.0.29-darwin-arm64.tgz`와 함께 publish되었다. S185의 view background를 담는다.
- S188: guard의 각 `unwrap_or`가 기본값을 설명하고 각 guard emit가 event 이름을 밝혀 event-source 검사가 통과한다.
- S185: `view` 이벤트가 그 frame의 기본 배경(테마 배경이나 OSC 11 색)인 `background`를 담고, 기본 배경이 마지막 `view` 이벤트와 다른 frame은 `view` 이벤트를 보낸다. plugin terminal 0.0.47이 이를 요구한다.
- S187: S181 소스를 rustfmt로 정리해 Rust 형식 검사가 통과한다. 코드는 바뀌지 않았다.
- S177: `open_shell`은 owner를 하나의 `ShellOwner`(설정 디렉터리와 surface)로 받아 함수가 인자 일곱 개를 가지며, 경고를 오류로 보는 clippy 검사가 이를 통과한다. 후보는 0.0.28이다.
- S176: 각 shell session process는 요청의 surface를 담은 `SOKSAK_SURFACE`와 연결의 설정 디렉터리를 담은 `SOKSAK_CONFIG_DIR`을 가지며 상속한 값을 대체한다. surface가 없는 process는 `SOKSAK_SURFACE`가 없다. `ShellRequest`가 surface를 담는다.
- S175: SGR 2(dim, faint) cell을 전경색의 각 채널을 3분의 2로 줄여 그린다. engine은 cell의 DIM flag를 넘기고, 색이 없는 cell은 흐려진 기본 전경색을 쓰며, dim이 아닌 cell은 색을 그대로 둔다. 화면 hash에는 dim flag가 들어간다.
- S174: draw memory test가 화면 10개를 돌아가며 그리고 400번 draw 세 구간의 남은 block을 센다. 마지막 구간은 draw 수보다 적은 block을 남겨야 하므로, 한도가 있는 system cache를 남은 객체로 세지 않는다.
- S173: candidate는 0.0.27이다.
- S172: frame의 draw 함수마다 자기 autorelease pool을 비워서, pool이 없는 thread에서 draw해도 `NSMutableData`가 남지 않는다. 22시간 draw한 sidecar는 이런 객체와 pool page를 467 MB 남겼었다.
- S171: 한도에 이른 terminal history가 더 이상 memory를 할당하지 않음을 test가 잰다(120열, 10000행에서 34.7 MB).
- S169: one-shot `screen.observe` 요청과 `screen.observed` 응답, 그 오류를 제거하고 strip renderer는 다시 render metadata를 수집하지 않는다. `screen.read`·`screen.watch`·frame identity는 유지한다.
- S165: make가 CARGO_HOME의 bin 폴더(CARGO_HOME이 없으면 `~/.cargo`)를 PATH에 넣으므로 GitHub runner에서 rustup이 설치한 cargo를 찾는다.
- S164: Makefile이 `~/.cargo/bin`을 PATH에 넣고 거기서 한 번 정한 cargo를 실행하므로, GNU Make 3.81이 shell 없이 실행하는 recipe 줄에서도 make가 shell profile 없이 rustup의 cargo를 찾는다.
- S163: Cargo를 실행하는 모든 명령이 `node --test tests/`를 포함해 Makefile의 `MACOS_MINIMUM`인 macOS 14.4로 build하고, linker가 더 새 macOS용 object를 보고하면 실패한다. 모든 link의 중복 `-lc`는 통과한다.
- S162: PTY write 순서 test는 출력을 버리고 write 완료만 기다리는 대신 raw, no-echo child가 반환한 마지막 출력까지 모든 byte를 비교한다. 추적하는 순서 변경, 누락, 후행 중복 case가 이전의 잘못된 승인을 드러내며 이제 byte 비교에서 거부된다. 정상 case와 기존 queue/출력 경계 검사 4개가 macOS에서 통과한다.
- S154: push check와 CI가 push 범위에 commit message 검사 뒤 kit 0.0.14의 체크리스트 이력 검사 `sok-check docs --range`를 실행한다.
- S161: input과 paste의 모든 답이 요청의 cids를 밝히는 것을 test로 고정한다.
- S160: frozen install test가 `make install`이 채운 store를 읽으므로, GitHub의 답이 `make test`를 실패시키지 않는다.
- S159: `make build`가 Cargo가 실행 파일을 쓴 폴더, 곧 `CARGO_TARGET_DIR`이 가리키는 폴더에서 복사한다.
- S158: `Session not open` 답이 거절한 요청을 실으므로, 페이지가 알기 전에 다시 뜬 서비스에 닿은 입력을 페이지가 다시 보낸다.
- S157: 표면이 숨겨졌거나 raster에 칸 하나가 들어갈 자리가 없으면 session이 설정 없이 열리고, 실패한 open은 code `openFailed`로 답하므로, session을 기다리는 입력이 답을 받는다.
- S156: event 파일은 core event 계약의 번호인 schema 3으로 시작하므로 `sok debug query`가 읽는다.
- S155: lifecycle test가 shell의 보고를 기다리므로, 먼저 보고한 job이 test를 더는 실패시키지 않는다.
- S153: `rust-toolchain.toml`이 Rust 1.98.0을 선언하고 workflow가 그 version을 설치하므로, 한 commit의 모든 build가 같은 compiler를 쓴다.
- F476-vt: test가 선언된 version을 되풀이하지 않는다.
- F474-vt: release run이 v0.0.26을 게시했고 registry가 이를 올린다.
- F474-vt: 후보는 0.0.26이며 실행 파일은 `sok-vt-alacritty`와 `sok-vt-replay`이다.
- S152: 후보는 0.0.25이며 S150, S151를 담는다.
- S151: 터미널 영역을 벗어난 포인터 점이 입력 실패 대신 가장 가까운 칸에 속한다.
- S150: `view` 이벤트가 그 frame의 격자를 싣는다.
- S149: 공개된 0.0.24에서 45초 flood의 sidecar는 47 MB, application은 139 MB에 머문다. 한도를 두기 전에는 약 3 GB였다.
- S148: S131부터 S147까지 담은 version 0.0.24.
- S147: session은 상태가 바뀔 때만 잡은 입력을 보고하므로, 재연결이 이를 보고한다.
- S134: OSC 4와 OSC 52의 잘못된 payload는 payload 없이 `sequence.rejected`를 낸다.
- S133: `vte::Parser` 하나가 terminal보다 먼저 sequence를 찾는다. 그래서 CAN, SUB, ESC로 끝난 OSC가 뒤의 출력이나 mark를 잡지 않고, 제어 byte가 든 erase가 제자리에서 지우며, 모르는 CSI, DCS, ESC와 1402200 byte를 넘는 sequence가 거부된다. flood의 peak는 65536 byte로 줄었다.
- S146: 검사와 더하기가 input의 lock 안에서 실행되므로 동시에 쓰는 writer들이 queue 한도를 넘지 않는다.
- S145: 위쪽 가장자리를 일부 넘어 scroll된 inline image는 anchor 행이 떠날 때 사라지지 않고, 마지막 행이 떠날 때까지 잘려서 그려진다.
- S142: frame의 가장자리를 넘는 유효한 inline image는 잘려서 그려지고 완전히 밖에 있는 image는 아무것도 그리지 않는다. 그래서 그런 image가 session의 모든 frame을 실패시키지 않는다.
- S143: 종료 중인 group의 test는 kernel이 signal을 거부할 때까지 기다린다. 그래서 종료 flag와 거부 사이에 받아들여진 signal이 test를 실패시키지 않는다.
- S144: 잃어버린 write 결과의 default가 이유를 적으므로 source가 `make test`의 census를 통과한다.
- S139: ImageIO가 해독하지 못하는 data의 inline image는 저장할 때 거부된다. 페이지는 payload 없이 `sequence.rejected`를 받고, `image.inline` event는 보내지 않으며, frame은 그 image 없이 그린다. draw가 그 image 때문에 frame 전체를 실패시키지 않는다.
- S136: synchronized update(DEC 2026)가 닫히지 않으면 여는 sequence 뒤 150 ms에 끝난다. frame clock이 라이브러리가 정한 기한에 `stop_sync`를 호출하고, update가 잡고 있던 출력을 그린다. timer는 update가 잡혀 있는 동안에만 존재한다.
- S141: 명세는 fork와 exec 사이의 job이 zsh의 hangup을 잃을 수 있음을 적고, close test는 timer 대신 job의 보고를 기다린다.
- S140: history 한계의 flood는 행을 다시 쓴다. 가득 찬 history 위의 peak가 65471072 byte에서 다시 256608 byte가 된다.
- S138: 요청 줄은 64 MiB message 한도를 가진다. 한도를 넘는 줄은 `message exceeds 67108864 bytes`로 거부되고, 줄 decoder가 오류 뒤 stream을 끝내므로 그 연결의 입력도 끝난다.
- S137: OSC 7은 `file` 스킴만 받아들인다. `kitty-shell-cwd` URI는 OSC 7 오류로 거부되며, 이 service의 shell integration은 `file`로 보고한다.
- S135: history 상한에서도 inline image가 출력과 함께 움직인다. scroll generation이 상한을 넘어 버린 줄을 세며, 일반 출력에서도 그렇다.
- S132: 세션을 닫으면 child에 먼저 SIGHUP을 보내고 최대 250 ms 뒤 SIGKILL을 보내므로, prompt에 있는 shell은 자기 job을 끝낸다.
- S131-6: input 요청은 PTY 출력을 소비하지 않으므로 출력 flood 중에도 끝난다.
- S131-5: close 표의 각 행에 test가 있고, reaper의 보고가 동시에 준비되어도 요청된 close가 이유를 정한다.
- S131-4: child가 끝나면 마지막 출력을 `Exit` 앞에 보내고, queue의 입력을 `child exited`로 실패시키고, master를 닫고, frame clock이 쥔 화면을 그린다.
- S131-3: queue의 입력 상한은 64 MiB다. 넘는 사람의 입력은 명시적 오류로 거부되고, 엔진 응답은 읽기를 멈추고 `input_held`를 보고한다.
- S131-2: I/O task 하나가 세션을 읽고 쓴다. 읽기는 64 KiB 16 chunk에서 멈추고, write는 surface task에서 기다리지 않으며, surface는 write 결과로 acknowledgement를 보낸다.
- S131-1: 세션은 ring과 attach 경로를 쥐지 않아 소비된 출력의 복사본을 남기지 않는다. persistent가 아닌 연결은 끝날 때 자기 세션을 닫는다.
- S130: 0.0.23의 frame 비용을 쟀다. status line은 frame당 1.7 ms, 20행은 frame당 3.0 ms다.
- S129: S122부터 S128까지 담은 version 0.0.23.
- S110: 서비스 start의 status 5는 process identity library의 readback 결과이며, pin된 library 0.0.25는 찾은 값을 적는다.
- S128: sidecar는 `Closed:` 사유로 닫은 항목을 받아들이는 records kit 0.0.6을 쓴다.
- S127: 세션의 image surface는 바뀐 행의 strip만 다시 그린다.
- S126: 엔진은 cell마다 할당하지 않고 화면을 만든다.
- S125: service는 frame마다 screen 메시지를 보내지 않고, `screen.read`에 full form으로 답하며, frame의 커서나 scrollback이 바뀌면 `view` event를 보낸다.
- S124: event log가 저장하지 않는 record의 frame은 hash하지 않는다.
- S123: frame 시계가 잡아 둔 출력이 화면을 만들지 않음을 test가 잰다.
- S122: 출력을 33 ms frame 시계에 맞춰 그리고, 입력 뒤 200 ms 안의 출력은 바로 그리며, 시계가 잡아 둔 출력은 화면을 만들지 않는다.
- S120: S119를 담은 version 0.0.22.
- S119: host가 image region이 그리지 않는다고 알리는 동안 surface는 frame을 그리지 않고 `screen` event를 보내지 않으며, region이 다시 그리면 바뀐 화면을 한 번 그려 보낸다. 이전 generation의 drawing 상태는 무시하고, 잘못된 drawing message에는 `invalidParams`로 답한다.
- S118: S117을 담은 version 0.0.21.
- S117: 동시에 시작하는 세션은 각자의 임시 파일로 shell integration 파일을 쓰므로, terminal 여러 개를 한 번에 열어도 `install shell integration file ...: No such file or directory`로 실패하지 않는다. Red: 동시 설치 test가 그 오류로 실패했다. Green: 통과한다.
- S115: S114를 담은 version 0.0.20.
- S116: diagnostic package test는 각 screen message를 앞 message의 화면에 적용하므로, `cells` 없는 변경 형식이 더 이상 candidate release를 실패시키지 않는다. Red: candidate release가 `screen cells are required`로 실패했다. Green: 통과한다.
- S114: 모든 `screen` 메시지는 `number`를 담고, resize 뒤, 재연결 뒤, 보내지 못한 메시지 뒤, `screen.read`, 행의 절반 넘게 바뀐 경우의 전체 형식을 빼면 그것이 가리키는 보낸 메시지 뒤에 바뀐 행만 담는다(`base: false`, `previous`, `changed`). 줄은 칸을 복사하지 않고 가진 행에서 쓴다.
- F355-4-vt: 0.0.18판. `make release OUT=<folder>`는 실행 비트를 보존하는 `vt-alacritty`의 `npm pack`으로 release를 쓰고, release.yml은 더 이상 core release의 sok를 내려받지 않는다. core가 sidecar의 `npm pack` 파일을 설치하고 `sok sidecar release`가 없기 때문이다. core 의존은 core release `v0.0.25`에 pin된다.
- F272-vt-sidecar: `main`에 push하면 tag가 없을 때 `soksak-release-gate`로 선언된 version을 core release `v0.0.21`의 `sok`와 함께 release한다. core에 대한 의존은 그 release의 pack된 release 파일이다. 어떤 workflow도 core를 checkout하지 않는다.
- S111-1: 서비스는 도착한 지 10초 뒤에도 진행 중인 요청을 operation, surface, 기다리는 단계와 함께 오류 event `sidecar.vt.request_waiting`으로 기록한다. 그래서 input loop나 surface actor의 멈춤이 기다리는 요청을 밝힌다.
- S109: owner close나 retain 뒤에, session이 끝난 surface의 메시지는 stale attachment로 거부되지 않고 새 surface의 메시지로 처리된다. 연결이 그 surface의 송신기와 부착 판을 지우기 때문이다.
- S108: `scroll` operation은 선택적 boolean `shift`를 담을 수 있다. Shift를 누른 채 wheel을 쓰면 마우스 보고를 건너뛰고 viewport를 움직이거나 alternate scroll 키를 보낸다. `shift`가 없으면 Shift가 없는 scroll이므로 `shift`를 보내지 않는 page가 계속 동작하며, boolean이 아닌 `shift`는 `invalidParams`로 거부된다.
- S107: 서비스는 마우스 모드가 바뀔 때마다 `sidecar.vt.mouse_modes`를, scroll operation마다 `sidecar.vt.wheel`을 경로와 그 시점의 모드와 함께 기록하므로, wheel이 프로그램에 갔는지 viewport로 갔는지 로그에서 확인된다.
- S45: 거부 `selection presentation is still pending`은 S43 수정을 담은 v0.0.9 이후에 없다. 이 항목은 code 변경 없이 닫힌다.
- S18: `ci.yml`이 macOS runner에서 이 저장소의 테스트를 실행하고, `release.yml`이 push된 tag v0.0.3부터 v0.0.11까지 각 tag의 sidecar archive를 게시했다.
- S106: Stale attachment 또는 malformed로 거부된 detach도 비어 있지 않은 string request가 있으면 request, name, generation, error를 담은 `body.image.detached`로 답하므로, host가 10초 timeout까지 답을 기다리지 않는다.
- S105: 추적되는 source의 주석을 영어로 쓰고, `make test`는 다른 언어의 주석을 실패시킨다.
- F275-vt-sidecar: `make install`이 고정된 의존성을 설치한다. 시험, 검사, build는 더 이상 설치하지 않는다.
- F274-1-vt-sidecar: make target 시험은 중첩된 make의 directory 줄 없이 recipe를 출력한다.
- S104: recovery verifier가 `actions`와 `preedit`의 input transaction을 보낸다.
- S103: core SDK, process identity package, `CORE_COMMIT`을 보고하는 lock 복구를 받아들이는 census의 core commit에 pin한다.
- S102: `vt-core/src/pty.rs`의 poisoned lock 복구마다 호출 자리에서 `into_inner`로 guard를 꺼내므로 core census가 이를 받아들인다.
- F274-vt-sidecar: pre-push hook은 push가 게시하는 commit message만 검사한다. 시험과 검사는 CI가 실행한다.
- S101: vt-core 시험은 input transaction을 보내고, 오류 문장을 `reason`에서 읽고, marked range를 preedit 안에 두며, JSON Schema catalog를 읽으므로 `make test`가 통과한다. Production 코드는 바꾸지 않았다.

- S100: Replay 시험은 input transaction을 보내고 그려진 각 image에 generation과 raster를 담아 답하므로 service가 시험이 기다리는 frame을 그린다. 반복 target이 2회 중 2회 통과한다.

- S86-2: Terminal 0.0.21과 함께 local 설치한 diagnostic package에서 bounded event writer를 검증했다. 연속 ASCII 입력은 기존 package에서 실패하고 수정 package에서 통과하며 종료 후 승인된 기록 50개 전체의 순서가 유지된다. 실패한 package 검사는 diagnostic 증거를 보존한다. 공개 release는 포함하지 않는다.

- S87: 큐의 flush는 다음 요청을 소비하지 않고 자신의 FIFO 경계에 응답한다. 제어된 owner는 수정 전 두 번째 응답 누락으로 실패하고 수정 후 통과하며 event-contract 14개가 통과한다. Application 전달은 남아 있다.

[English](CHANGELOG.md)

## 미배포

- F460-vt: `.gitignore`가 local 출력 폴더 `/build/`를 지정한다.
- F472-vt: 명령 이름이 하는 일을 말하고, `sok-check commands`가 이를 강제한다.
- F468-vt: 저장소가 `event-sources.json`과 함께 kit의 `soksak-check docs`와 `soksak-check events`를 실행한다.
- F466-vt: 저장소가 local build log와 임시 log의 인용을 보고하는 kit release를 pin한다.
- F467-vt: 저장소가 `@soksak/kit`을 pin한다.
- F463-vt: 저장소가 checks kit과 실행 파일 하나 `soksak-check`를 쓴다.
- S113: version은 0.0.19다.
- F355-3-4-vt: 검사는 core의 plugin API 대신 records kit과 events kit release에서 오고, core checkout의 census 검사를 실행하던 `SOKSAK_EVENTS`는 지웠다. Red: `the checks come from the kit releases, and no check takes a command or the plugin API of core`가 실패했다. Green: 통과하고, workflow, events, census test가 통과한다.
- S112: `pnpm-workspace.yaml`이 core git source의 build script를 더는 허용하지 않는다. 의존이 install script가 없는 core v0.0.21의 packed release 파일이기 때문이다.
- S97.1, S75.2, S86-3: v0.0.17이 게시되었고 registry가 이를 올린다.
- S76-2: `make test`는 doc test를 실행하지 않는다. `CompositionState`의 doc 예제는 `test_composition_state_not_composing` unit test와 중복되었고, 이 unit test는 cargo-nextest로 자체 elapsed time과 60초 제한을 받아 실행되므로 doc 예제를 설명 문장으로 바꾸었다. 변경 전에는 doc test가 test별 시간 없이 끝났고, 변경 후에는 Rust test 488개가 각각 RUNNING 줄과 elapsed time이 있는 PASS 줄을 출력하며 `make test`가 exit 0으로 끝난다.

- S76-1: `make test`는 Rust test 각 결과 앞에 RUNNING 줄을 출력한다. nextest 0.9.146의 human output에는 시작 줄이 없으므로 `scripts/nextest-run.mjs`가 test마다 started event를 내는 cargo-nextest의 libtest JSON 출력을 읽는다. 변경 전에는 Rust test 결과 488개에 RUNNING 줄이 없었고, 변경 후에는 `make test`가 RUNNING 줄 488개를 출력하며 각 줄 뒤에 PASS 줄이 있고 exit 0으로 끝난다.

- S76: `make test`는 Rust test를 `.config/nextest.toml`을 쓰는 cargo-nextest 0.9.146으로 실행하며, 각 test의 결과와 elapsed time을 보고하고 60초 뒤 test를 종료한다. 전체 suite 제한은 두지 않는다. 최종 실행은 Rust test 488회 실행, node test 30개 중 29개 통과(1개 건너뜀), records 검사를 통과했다. Doc test는 여전히 `cargo test --doc`으로 실행되어 test별 시간이 없고(S76-2), nextest는 10초 안에 끝나는 test의 시작 줄을 출력하지 않는다(S76-1). CI는 `taiki-e/install-action`으로 cargo-nextest를 설치한다.

- S99: 정확한 repository identity로 pinned Darwin process-identity Git dependency의 pnpm 11.24.0 `prepare` script 실행을 허용한다. Clean-consumer owner는 approval 없이 exit 0 후 package 누락으로 실패하고, 새 isolated store에서 approval 적용 후 통과해 `prepare: make` 뒤 manifest, header, static library, pkg-config file을 확인한다. Core package 또는 release 변경은 포함하지 않는다.

- S98: plugin SDK, Darwin process-identity dependency와 release build checkout을 0.0.21을 선언한 공개 core commit으로 맞춘다. Clean pnpm 11.24.0 lock-only resolution은 두 package를 0.0.21로 기록하며, 기존 developer link 환경에서 installed-package consumer가 통과한다. Clean frozen install은 exit 0이지만 optional native package를 resolve하지 못해 (`MODULE_NOT_FOUND`) S73-1은 열린 상태로 둔다. Release는 포함하지 않는다.

- S97: AppKit `cancelOperation:`을 terminal Escape로 매핑해 확정된 Hangul과 Escape를 순서가 유지된 한 번의 write로 PTY에 보낸다. Owning service test는 결합 transaction, cancel 단독, 일반 Escape, 최종 preedit 제거, 알 수 없는 selector의 원자적 거부를 확인한다. Selector mapping owner도 통과한다. Application, activation, full suite 또는 공개 release는 포함하지 않는다.

- S93: json!을 통해 cell tree를 복제하지 않고 소유한 정규화 screen body를 surface envelope로 옮겨 serde_json으로 직렬화한다. Raster와 plain sender가 문서화한 encoder를 사용한다. 8,192-cell 회귀 검사는 수정 전 allocation 57,372회로 실패하고 수정 후 64회 상한을 통과하며 모든 값과 escape byte를 보존한다. 영향받는 owner 네 개가 모두 통과한다. Trace 없는 양 host benchmark는 전체 report를 보존하며 여전히 성능 목표에 실패한다. Diagnostic 설치를 복원하고 성능 acceptance는 열어 둔다.
- S94: Raster draw 뒤 원본 screen을 blocking message preparation으로 옮겨 task closure의 deep copy를 제거하고 render-layout copy와 screen message 내용은 유지한다. Red: owning 8,192-cell preparation case가 64회 transfer 상한에 8,260회 allocation으로 실패한다. Green: 같은 case가 2회 allocation으로 통과하며 surface, frame, dimensions와 8,192개 cell 전체를 검증한다. Preparation owner 세 개, screen-message owner 10개, frame-record coherence, image-envelope output, page screen-wire, inline-image raster owner가 통과한다. Workspace 전체 format check는 변경하지 않은 `vt-core/tests/pty/lifecycle_test.rs` formatting 차이로 실패하며 변경한 test file은 format했다. End-to-end 성능 acceptance는 미완료다.
- S95: Diagnostics library clippy 지적 네 건과 지정 lifecycle test file의 formatting을 해결한다. Checked viewport conversion을 직접 반환하고 row 초기화에 `Vec::new`를 사용하며 dispatch payload를 버리지 않고 `SendError<Dispatch>`를 boxing하고 session에 맞는 daemon error 전송을 match guard로 합친다. Diagnostics library clippy가 통과하고 closed-surface owner는 0.142초에 통과하며 변경 Rust 파일의 rustfmt도 통과한다. Full suite와 runtime 검사는 포함하지 않는다.
- S96: 소유한 normalized cell array와 frame, render, cursor 값을 `json!`으로 Value tree를 다시 만들지 않고 screen body에 직접 넣는다. 8,192-cell owning Red는 `message_cells` allocation 73,730회, 변경 전 전체 body 131,127회, 중복 복사 57,397회를 측정한다. Green은 같은 owner에서 고정 metadata allowance 128회 안으로 통과하고 모든 message field와 cell 및 기존 screen hash를 확인한다. Screen-message golden, frame-record correlation, consumer screen-wire와 diagnostics library clippy owner가 통과한다. Suite, runtime, end-to-end performance 검사는 주장하지 않는다.

- S92: 기존 event에서 image-response channel/actor queue 시간을 전체 consumed 대기와 구분한다. 처리 timestamp 하나를 사용하고 frame debug logging이 켜진 경우에만 ingress clock을 측정하며 수집하지 않은 ingress timestamp는 null로 유지한다. Field 누락 owner가 수정 전 실패하고 수정 후 통과하며 catalog owner와 양 host 로컬 geometry 사례도 통과한다. 현재 응답 160건 모두에 queue timing이 있다. Scheduling과 frame 소유권을 유지하고 양 검사 설치를 복원하며 성능 acceptance는 열어 둔다.

- S73-2: 공개 package resolution과 build file로 설치된 Darwin native process-identity package를 검증한다. 소유 consumer 검사와 macOS arm64의 표준 sidecar build가 통과한다. 로컬 override를 누락한 remote-install fixture를 대체하며 로컬 workspace/lock override는 commit하지 않고 외부 Git-ref 설치 acceptance는 S73-1에 유지한다.

- F239-77-vt-sidecar: 일치하는 설치 diagnostic cohort로 로컬 schema-3 catalog acceptance를 완료한다. 현재 SDK가 source 34개와 pending rule 0개, event 32개를 검사하며 양쪽 host 설치본의 catalog가 source와 정확히 일치하고 application log audit을 통과한다. Public publication은 별도다.

- S88-2-1: 검증된 recovery 수정을 로컬 설치 Darwin diagnostic package에 전달한다. Package owner가 metadata, engine trace와 연속 logging으로 통과하며 양쪽 application host는 retention 완료 후 shared service를 유지하고 모든 terminal child를 회수한다. 주입된 poison recovery는 source fixture가 입증한다. Public release나 IME acceptance는 포함하지 않는다.

- S88-7: 저장한 값을 재구성하지 않고 남은 PTY session 필드 guard와 poisoned child condition wait를 회수한다. 제어된 Red case 열 개가 Green이 되고 기존 Rust owner 여덟 개가 통과한다. current-core catalog/census owner 두 개가 통과하며 VT source 감사 S88은 finding, pending rule, marker 오류 0개로 완료한다. local application 전달은 남아 있다.

- S88-4-1: 남은 feature-gated PTY wait-fault fixture를 공개 module 및 동작을 유지하며 소유 test 디렉터리에 배치한다. 기존 일회성 wait-failure owner가 통과한다. test 전용 source match 두 개를 production 분류에서 분리하며 production match 20개가 남는다. census 기준이나 제외 설정은 바꾸지 않는다.

- S88-6: retained 데이터나 수신자를 교체하지 않고 PTY output과 attachment lock을 회수한다. 각 필드 회수를 session identity와 함께 한 번 기록한다. 제어된 Red case 세 개가 Green이 되고 기존 replay/buffer owner 세 개가 통과한다. source census는 29건에서 22건으로 줄며 local diagnostic 전달은 남아 있다.

- S88-5: 연결 event writer를 사용해 poisoning 후 image transfer store를 회수한다. frame 소유와 종료 상태를 유지하고 회수를 한 번 보고하며 정확한 응답으로만 release한다. 제어된 Red case 세 개가 Green이 되고 기존 connection/image owner 네 개가 통과한다. source census는 모두 PTY에 남은 finding 29개로 30개에서 줄었다. 설치된 application 전달은 남아 있다.

- S88-4: 기존 watchdog, PTY lifecycle 및 feature-gated event fault fixture를 소유 test 디렉터리에 배치한다. 실행 test 코드, feature 제공 범위, 공개 helper method와 test 이름을 유지한다. 소유 case 일곱 개가 통과한다. 기준이나 제외 설정 변경 없이 test 전용 census match 열한 개를 production 분류에서 분리하며 production lock finding 30개가 남는다. test 배치 및 분류이며 runtime 수정이 아니다.

- S88-3: production 접근 여섯 곳에서 PTY session registry를 회수하고 공유 map을 유지하며 poisoning마다 한 번 기록한다. 제어된 Red case 세 개가 Green이 되고 실제 PTY close/exit와 재연결 owner가 통과한다. unknown-session 오류는 유지한다. source census는 47건에서 41건으로 줄며 local package 전달은 남아 있다.

- S88-2: poisoning 후 engine event queue를 회수하고 FIFO event를 유지하며 내부 runtime 오류 하나를 기존 구조화 오류 writer로 보고한다. headless 동작에서도 내부 runtime 실패를 program sequence rejection과 구분한다. 제어된 owner 네 개와 기존 event owner 세 개가 통과한다. source census는 55건에서 47건으로 줄었다. 설치된 application 전달은 남아 있다.

- S88-1: 정상적인 optional caret, viewport, blank-row 및 diagnostic metadata 기본값의 이유를 기록하고 비어 있지 않은 extent maximum의 fallback을 caret에서 시작하는 fold로 바꾼다. frame owner 두 개가 통과한다. current-core census는 60건에서 55건으로 줄고 남은 항목은 모두 poisoned lock이며 catalog는 event 32개를 수용한다. conformance 감사이며 새 display 수정은 아니다.

- S91: pending-image fixture가 관계없는 stale identity 대신 실제 첫 frame에 응답하게 한다. 이전 fixture는 unchanged source에서 실패하며 정확한 frame 계약과 충돌한다. 수정 owner는 기존 image 부재 구간 전체를 관측하고 다음 frame identity를 검증해 통과하며 production 코드와 시간 제한은 바꾸지 않는다.

- S90: raster 관련 screen JSON을 runtime blocking pool에서 준비해 async worker가 image output을 처리할 수 있게 한다. 완전한 screen/frame 데이터와 FIFO 순서를 유지하며 preparation 및 task 실패를 보고한다. 제어된 Red가 Green이 되고 집중 owner 일곱 개가 통과한다. 두 설치 diagnostic host의 log 감사와 정리가 통과하지만 drag latency와 capture 수용은 미완료다. unchanged source에서 재현한 기존 stale-response fixture 실패는 S91로 추적한다.

- S89-1: 새 host 설정에 diagnostic candidate를 설치하고 완료된 supplier wait 104개 전체를 정확한 host 수신 및 응답과 연결한다. 측정 시간 대부분은 host 수신 전이며 응답 후 지연은 0.521 ms 미만이다. 두 log 감사와 process 정리는 통과하지만 두 drag 기록은 변경하지 않은 33 ms cadence 기준을 계속 초과한다. 공개 release는 포함하지 않는다.

- S89: 기존 consumed-wait event에 정확한 image name, generation, raster, sequence를 추가한다. served-protocol owner는 수정 전 name 누락으로 실패하고 수정 후 통과하며 catalog owner 다섯 개가 모두 통과한다. event는 debug gate를 유지하며 구간은 supplier actor 및 transport 작업을 포함한다. 설치된 application 전달은 남아 있다.

- S86-1: Schema-3 catalog와 bounded event writer를 현재 VT 0.0.17
  protocol source와 통합한다. 설치된 native package 0.0.21로 diagnostic
  service가 build되고 writer 14 case 및 catalog 선언/emit-name 5 case가
  통과한다. Current-core catalog 검증은 event 32개를 수락하지만 전체 census는
  S88에서 추적하는 기존 source 60곳을 보고한다. Source integration으로 설치
  package 검증이나 publication 통과를 주장하지 않는다.

- S86: 도착 메시지와 독립적으로 event-writer batch deadline을 유지한다.
  연속 non-error traffic이 더 이상 입력이 멈출 때까지 100 ms flush를 미루지
  않는다. 새 owner는 수정 전에 268 ms 연속 입력 중 저장 기록 0개를 재현하고
  수정 후 event-contract 14 case가 수락 이벤트 순서를 유지하며 통과한다.
  Integration, diagnostic package delivery 및 publication은 열어 둔다.

- F239-77-vt-sidecar: VT 0.0.17 package catalog를 schema 3 JSON Schema로
  변환하고 event와 chain 선언을 유지한다. Red: 현재 core reader가 schema-2와
  compact-field 문제를 보고했다. Green: focused catalog test와 current-core
  catalog 검사가 통과한다. Runtime acceptance에는 current schema-3 plugin
  catalog를 새로 설치해야 하며 candidate의 P47 executable과 replay bytes는
  그대로 유지한다.

- S85: S84의 current ordered input transaction을 검증하는 VT 0.0.17
  local diagnostics candidate를 준비한다. Archive smoke는 strict insert action과
  필수 최종 preedit을 보내고 correlated acknowledgement 및 일치하는
  `render.frame`을 확인한 뒤 제어된 PTY output과 순서 있는 engine-trace `feed`
  chunk에서 복원한 정확한 command bytes를 검증한다. Red: VT 0.0.16은
  `invalidParams: input requires bytes or keys field`로 응답했다. 첫 candidate
  smoke에서 PTY trace 입력이 여러 read record로 나뉠 수 있음을 확인해, 검사는
  decoded chunk를 순서대로 결합한 뒤 정확한 input을 비교한다. 최종
  `make candidate-release`는 exit 0이고 version/package 검사 2/2가 통과한다.
  Local darwin-arm64 archive SHA-256은
  `6f3b7247bd1e14cc3ce4f25717abd0f5c7ad0e69ca79b6867cf90b5e0bfa7f9c`다.
  Diagnostics feature를 강제했고 macOS 최소 버전은 14.4다. Application
  launch, native input, tag, public release, registry 변경은 실행하지 않았다.

- S84: Native input report를 action과 필수 최종 preedit snapshot을 가진 하나의
  순서 있는 VT transaction으로 적용한다. 서비스는 부작용 전에 field 전체를
  검증하고, 순서 있는 action byte를 한 번 쓰고, 최종 preedit을 한 번 적용하며,
  앞으로 도착할 echo를 기다리지 않고 이미 준비된 PTY output을 최종 frame 전에
  반영한다. Red: 변경 전 input 처리는 legacy `bytes` 또는 `keys` field가 없다는
  이유로 `one_ordered_input_transaction_writes_actions_once_and_applies_final_preedit`
  을 거부했다. 변경 전 write failure 응답은 제출한 batch가 PTY에 일부
  전달됐는지 알 수 없다는 사실도 빠뜨렸다. 변경 전 key parser는 `text`가 없는
  native non-character key action도 거부했다. Green: non-Char key는 `text` 없이
  허용하고, `Char`에는 string `text`를 요구하며, null `Char` text나 다른 key의
  text는 부작용 전에 거부한다. 순서 있는 action과 늦은 invalid action 검사도
  통과한다.
  Ready echo cursor 검사는 중간 column 12 frame 없이 column 16의 frame 하나를
  확인하고, 기존 immediate echo 검사는 여섯 glyph baseline 및 split/combined
  기준을 유지한다. 제어된 write 실패도 원래 reason 보존, 제출한 PTY write의
  진행 상태 불명 명시, 재시도 없음으로 확인한다. 여섯 focused case가 통과한다.
  Application runtime, activation, package build, release는 실행하지 않았다.

- S83: diagnostics가 포함된 VT 0.0.16 local candidate를 준비한다. 일반
  `make release`는 non-diagnostic 상태를 유지하고, `make candidate-release`는
  `FEATURES=diagnostics`를 강제해 packaged binary smoke check를 실행한다.
  Red: `SOKSAK_VT_TRACE_DIR`를 설정해도 변경 없는 0.0.15 archive는
  `{generation:1,raster:1,sequence:1}` frame과 `render:null`을 보냈다. Green:
  0.0.16 archive는 실제 draw frame의 render metadata, 제어된 PTY 출력, 그
  출력이 기록된 engine trace를 확인한다. Version 및 package smoke 검사는
  2/2 통과하고 locked Cargo metadata와 Node syntax 검사도 통과한다. Local
  darwin-arm64 archive SHA-256은
  `f022206b32e5b44f03a7f236bad5b47f26c6c94fc4144039359f6ed28491bb85`다.
  Build는 macOS 최소 버전 14.4를 사용했고 compiler warning은 없었다. GUI,
  native input, application launch, public release는 실행하지 않았다.

- S82: S81을 담은 VT 0.0.15 local candidate를 준비한다. Package
  metadata, 두 Rust crate, Cargo.lock이 0.0.15를 선언한다.
  `tests/versions.test.mjs` 1/1과 locked Cargo metadata가 통과한다.
  공식 debug `make release` target은 선언된 native process-identity
  package 0.0.21과 기존 core native pkg-config dependency를 사용해
  `soksak-sidecar-vt-alacritty-0.0.15-darwin-arm64.tar.gz`를 만들었다.
  SHA-256은 `c3532df4b23a92de04cbf9eabb72e782d743d85861901b0cfe99b7158fb735ef`다.
  Build는 선언된 macOS 최소 버전 14.4를 사용했고 compiler warning은
  없었다. Deployment pin은 유지한다. Artifact는 local에 있으며 공개
  release나 runtime 검증을 주장하지 않는다.

- S81: 유효한 preedit grapheme을 renderer copy에서 terminal 행에 wrap하고 선택 caret을 보인다. 마지막 열의 width-2 grapheme은 분리하지 않고 다음 행으로 이동하며 한 열 raster에서는 pixel을 자른다. 기존 wide cell과 overlay가 겹치면 copy에서 기존 span 전체를 지운다. 행 끝의 전체 preedit end boundary는 UTF-16 위치를 유지하고 비어 있는 다음 행 대신 마지막 점유 cell을 frame-effective caret으로 사용한다. `screen.cursor.row/col`은 hash/replay용 raw engine 값을 유지하고, 필수 `screen.cursor.caret`은 accepted frame의 같은 layout에서 온 좌표이며 accepted frame이 없거나 dirty future frame이면 null이다. Red: 변경 전 renderer는 마지막 열의 width-2 preedit을 거부했다. 초기 wrap draft에서 두 rows=1 end-boundary test는 caret이 빈 행에 놓이고 viewport가 glyph를 자르는 것을 검출했다. `screen_message_with_layout`의 항상 object caret도 headless screen test에서 실패했다. Green: frame test 31/31, screen-message test 10/10, cropped metadata 1/1, S62 controlled draw-failure recovery와 dirty-future caret assertion 1/1, `cargo fmt --all --check`가 통과한다. Wails error sample에는 trigger preedit이 없어 runtime 원인은 모른다. Application, activation, package release는 실행하지 않았다.
- S80: S79를 포함한 VT 0.0.14 local archive를 준비한다. `vt-alacritty/package.json`, 두 Cargo crate, `Cargo.lock`이 0.0.14를 선언하고 `tests/versions.test.mjs` 1/1이 통과한다. 공식 debug `make release`가 SHA-256 `c95054417477a6a80e111265b1e84d3f514b1e7128ae46a4499287b22a80feda`인 darwin-arm64 archive를 생성했다. Deployment pin은 유지한다. Artifact는 local에 있으며 공개 release하지 않았다.
- S79.1: protocol test support module의 네 `ServeOptions` 초기화에 `submission_observer: None`을 추가한다. S79가 추가한 observer field 때문에 VT core library test target이 컴파일되지 않는다. 변경 전 컴파일 회귀 transcript SHA-256은 `405440fa05301622575dfa9997186107e1da5f9b686aa3b9c055920608da5ffc`다. 영향을 받은 library test target이 `cargo test --offline -p soksak-sidecar-vt-core --lib --no-run`으로 컴파일된다. `cargo fmt --all --check`, records 검사(104개 파일), `git diff --check`가 통과한다. Production 동작은 바꾸지 않았다.
- S79: 확정 insert와 결과 preedit snapshot을 기존 input request와 surface command 하나로 적용한다. Red: 새 split-request fixture가 확정 glyph 6개와 marked glyph 2개의 상태에서 glyph 10개를 그렸다. 변경 전 combined 처리도 combined bytes write가 시작되기 전에 ink glyph 6개, empty preedit인 frame 4를 제출했고 scripted echo 처리 뒤 확정 glyph 8개인 frame 5를 제출했다. 잘못된 compose와 valid bytes 조합은 오류 뒤 두 번째 acknowledgement를 반환하면서 byte를 썼고, 잘못된 bytes와 valid compose 조합은 상관관계가 없는 오류를 반환하며 preedit을 바꿨다. Green: 같은 controlled fixture가 OutputSink queue 경계에서 frame submission을 기록하고 combined frame 시도가 write 시작과 완료 뒤인지 확인한다. `Frame` pixel은 echo 처리 전 6개 glyph, 처리 후 8개 glyph를 측정하며 preedit 중복은 없다. 두 invalid-field test는 상관된 오류 하나, write 0회, preedit 불변을 확인한다. Request acknowledgement는 PTY echo와 별도로 기록한다. Protocol version, stored format, standalone input operation과 S78.1 metadata는 변경하지 않았다. Application이나 package build는 실행하지 않았다.

- S78.1: frame-bound diagnostic metadata에 실제 draw 색과 CoreText font run 수를 보고한다. Glyph metadata는 preedit overlay를 포함해 theme default와 inverse video를 적용한 effective sRGB foreground/background를 담고, 원래 PTY screen cell은 유지한다. 각 grapheme은 양의 CoreText run 수도 보고한다. Underline은 glyph foreground를 참조한다. Difference blend가 아닌 cursor는 실제 draw 색을, difference blend block cursor는 null을 보고한다. Red: 변경 전 metadata는 overlay·inverse의 effective color와 CoreText run 수를 제공하지 않았다. Green: default frame test 23/23, diagnostics frame test 26/26, screen-message test 3/3, same-frame serve contract 1/1, Menlo의 `A`와 Devanagari combining mark fixture에서 여러 CoreText run과 잉크를 포함한 grapheme bounds를 확인했다. `cargo fmt --all --check`와 104개 file records 검사가 통과한다. Local VT 0.0.13 diagnostic archive SHA-256은 `b8c47330a37b460322bf83003d7eadd6984092c0411496cb18d4ed769ba44c8b`다. 공개 release나 runtime capture는 진행하지 않았다.

- S78: diagnostic screen 메시지에 frame과 연결된 renderer geometry를 추가한다. 명시적으로 trace를 켠 diagnostic service만 같은 draw에서 나온 raster 형식·stride, grid와 cell metrics, CoreText 및 underline geometry, cursor bounds, glyph ink bounds를 보고한다. 기본 경로는 `render: null`을 보내며 셀별 bounds를 계산하지 않는다. Red: 변경 전 screen 메시지에는 필수 `render`가 없었고 frame identity가 다른 render도 허용했으며 Makefile은 Cargo feature를 전달하지 않았다. Green: 기본 frame test 23/23, diagnostics frame test 24/24, screen-message test 3/3, service frame/queue 상관관계, 비대칭 transform unit, default/diagnostics collection gate, Makefile target test 3/3, `cargo fmt --all --check`, records 검사(104개 파일)가 통과한다. `make release FEATURES=diagnostics`로 local VT 0.0.13 diagnostic archive를 만들었다. SHA-256은 `541f8c2dc283088c6a8f858882c013c90aaaf9df7a8f8cbca35e345c99520264`다. Public release와 live capture를 실행하지 않았다.

- S77.3: 새 detach request ledger를 네 protocol test fixture에서 초기화해 VT core library test target 컴파일을 복구한다. Red: 변경 전 compile이 네 initializer에서 E0063으로 실패했다. Green: protocol test 19개와 formatting checks가 통과한다.

- S77: Terminal session과 PTY를 유지하면서 현재 render owner를 해제하는 상관관계 `image.detach` 요청과 `image.detached` 결과를 추가한다. Detach는 image name과 generation으로 범위를 제한한다. Request replay는 tuple에 결합되며 새 owner가 나타나기 전까지 reconnect 뒤에도 idempotent하다. 이미 전송된 transfer는 정확한 응답 또는 연결 종료까지 불변으로 유지하고, 늦은 응답은 전체 frame identity가 일치해야 한다. Red: 변경 전 server는 detach에 응답하지 않았고, 잘못된 frame 응답이 새 pending draw를 해제했으며, reconnect 뒤 replay는 `requestMismatch`를 반환했다. Green: targeted `serve_contract` test 7개가 통과한다. Local VT 0.0.13 macOS arm64 build와 공식 archive 명령이 통과한다. Candidate archive SHA-256은 `7fb7c038dad01828f06c185d82040c5c14d3a7ff761f2593eaf9ed5d764a8a27`다. Public release는 게시하지 않았다. Event census가 `vt-alacritty/build.rs`에서 reason annotation 누락 3개를 계속 찾으며 S77.1이 이를 추적한다.

- S75.1: pnpm local link로 core process identity package 0.0.21을 연결해
  VT 0.0.13 candidate를 build하고 package한다. Sidecar deployment Git pin은
  그대로다. 공식 build와 release 명령이 통과했으며 archive는 local에만 있다.
  공개 release는 게시하지 않았다. 선언 Git pin의 fresh install을 검증하는
  S73-1은 계속 열린 상태다.

- S75: Preedit는 `text` 기준 UTF-16 범위 또는 null인 필수 `markedRange`를 가진다. Renderer는 유효한 비어 있지 않은 범위의 grapheme에만 밑줄을 긋고 `selectedRange`의 선택 동작은 독립적으로 유지한다. Protocol input boundary는 preedit를 enqueue하기 전에 잘못된 marked range를 거부해 거부된 입력이 surface state를 바꾸지 않는다. Red: 변경 전 renderer의 `preedit_underlines_only_the_marked_utf16_graphemes`와 input 경계의 `an_invalid_marked_range_is_rejected_before_preedit_changes_surface_state`가 renderer 오류 반복으로 실패했다. Green: frame test 22개, serve-event test 23개, 영향받은 serve-contract test 3개, format, package/crate version 검사, records 검사가 통과한다. VT candidate version은 0.0.13이며 transport protocol은 1을 유지하고 preedit는 다시 읽을 format을 바꾸지 않는다. pnpm이 resolve한 native process-identity package directory가 비어 `make build`의 `process-identity-check`가 `MODULE_NOT_FOUND`로 실패해 local candidate build는 대기 중이다. Release는 게시하지 않았다.
- S74: VT sidecar는 build 시 `sidecar.json.displayName`을 embed하고 host 환경 변수를 읽지 않고 등록한다. Red: 변경 전 service가 필수 환경 값을 보고하고 ready endpoint를 게시하지 못했다. Green: 변수 부재 또는 충돌 값에서 live LaunchServices identity가 embedded manifest와 일치하며, service-cleanup 10개와 log-dir 6개, format 검사, macOS arm64 build가 통과한다. Release는 게시하지 않았다.
- S73: VT service는 선언된 process display identity를 필수로 받아 runtime 초기화 전에 LaunchServices에 등록하며 executable 이름과 첫 시작 기록을 유지한다. Red: 변경 전 service에는 LaunchServices 항목이 없었고 identity 누락도 보고하지 않았다. Green: service cleanup test 8개, scoped event/records 검사, format 검사와 macOS arm64 local version 0.0.12 build가 통과한다.

- S72: pre-push 훅이 `make push-check`를 실행한다. 이것은 ci workflow와 같이 (`make build` 다음의) `make test`와 push 범위의 commit message 검사를 실행한다. Red: `tests/make-targets.test.mjs`가 없는 recipe와 없는 훅에서 실패했다. Green: 시험 2개 중 2개가 통과하고, `make push-check`가 통과한다.

- S69: 프로세스가 어떤 setup보다 먼저 첫 동작으로 기록을 한 번 쓴다. 표준 오류에 쓰는 text record `<UTC time> info sidecar vt: started`이고, host는 그것을 layer `sidecar`의 record로 저장하므로, 프로세스의 spawn부터 첫 기록까지의 시간이 보인다. 기록은 event file이 아니라 표준 오류로 간다. contract가 정한 file의 첫 줄은 `log.open`이기 때문이다. 깨끗하게 끝나는 실행은 이제 표준 오류에 정확히 이 기록만을 쓴다.

- S68: 새 커밋의 작성자는 `min-0-max <max@blue.tools>`다. `.mailmap`이 이전 이름 `min-median-max`를 잇고, 게시된 커밋은 다시 쓰지 않는다.

- S66: persistent service는 service folder가 지워지면(`folder-removed`), `endpoint.json`이 지워지면(`endpoint-removed`), `endpoint.json`이 다른 service를 가리키면(`endpoint-replaced`) 정상 정리를 거쳐 끝나며, 끝남은 그 reason과 함께 `sidecar.vt.session_stop`으로 기록된다. service는 `endpoint.json`이 자기를 가리킬 때만 그것을 지우므로, folder를 가져간 다른 service의 endpoint는 남는다. service 검사는 자신의 folder를 삭제 실패를 보고하는 guard로 지우고, SIGKILL로 끝난 service의 socket folder를 지운다.

- S67: `vt-core/tests/event_contract.rs`의 검사는 끝날 때 자신의 folder와 그 옆의 설정 folder를 통과하든 실패하든 지우며, 지우기 실패는 `error:`로 보고한다. 전에는 어떤 검사도 자신의 folder를 지우지 않아 실행마다 임시 folder에 `vt-event-contract-*` 항목이 남았다.

- S63.3: version 0.0.11이 S63, S64와 S65를 릴리즈한다.
- S65: `vt-alacritty/tests/log_dir_test.rs`의 검사는 통과하든 실패하든 시작한 service를 끝내고 그 folder를 지우며, service나 folder가 남으면 실패한다. 전에는 실패한 검사가 parent 1인 service와 그 folder를 남겼다.
- S64: 기본 정책은 모든 class에서 `error`만 저장하며, 첫 정책 전과 `log-policy.json`이 없는 동안 적용된다. 그러므로 `warn`, `info`, `debug`, `trace` event는 거부된다. 골든 사례 `vt-core/tests/fixtures/log-contract/policy-cases.json`은 core에서 복사했다. 테스트의 writer는 모든 level을 저장하므로 error보다 낮은 event를 검사하는 테스트에서도 저장된다.
- S63.2: image와 함께 열렸거나 configure된 image를 가진 surface에 대한 `image` 없는 `open`은 `imageAttached`로 거부되고 아무것도 바꾸지 않아, surface가 session의 출력을 계속 그린다. 이전에는 그런 `open`이 surface를 headless로 만들어 Enter 뒤의 출력이 다음 key나 focus 변화가 frame을 그릴 때에만 보였다.
- S63.1: `open`과 적용된 `image.configure`마다 surface에 남긴 그리기 mode를 `sidecar.vt.surface_mode` `{mode, cause}`로 기록해, 출력을 그리지 않고 처리하는 surface가 event log에 드러난다.
- S62: draw에 실패한 화면은 unsent로 남아, `screen` event가 어떤 frame도 담지 않은 화면에 대해 마지막으로 보낸 frame 대신 다음 frame을 가리키고 다음 변경이 그 frame을 그린다.
- S59: `screen` event가 그 화면을 보이는 frame의 `generation`, `raster`, `sequence`를 `frame`으로 싣는다. 그래서 screen 읽기가 표시된 frame을 이름으로 알린다. image 상태가 없으면 `frame`은 null이다.
- S60: `make hooks`가 `.githooks`를 hook 폴더로 정해, commit message의 형식이나 용어 규칙, record 규칙을 어긴 commit이 만들어질 때 거부된다.
- S58: 막힌 쓰기의 test가 고정된 시간 대신 응답의 첫 byte를 기다린다.
- S57: 모든 crate를 Rust edition 2024로 빌드한다. manifest가 `edition = "2024"`를 선언하고 동작은 그대로 둔다. 진단 build의 engine 기록 폴더는 시작할 때 `SOKSAK_VT_TRACE_DIR`에서 한 번 읽는다.
- S56: session의 close가 writer를 가져가기 전에 자식을 끝내므로, 읽지 않는 자식을 기다리는 write가 close를 붙잡지 않는다.
- S55: session의 write와 input loop의 소유자 닫기를 runtime worker 밖에서 실행하므로, 읽지 않는 자식을 기다리는 write가 runtime의 다른 task를 막지 않는다.
- S54: service가 policy 파일을 kqueue로 폴더와 파일에서 감시하므로 log 폴더에 쓰는 동안에도 변경을 받는다. `sidecar.vt.policy.watch_started`와 `sidecar.vt.policy.watch_event`는 level info로 선언한다.
- S49: host의 답은 놓인 surface가 남긴 transfer image를 이름, generation, raster, sequence가 모두 맞을 때만 놓으므로, 같은 surface의 다음 raster의 `consumed`가 surface에 닿고 그 configure가 그린다.
- S52: service가 1 s 이상의 runtime 멈춤을 `sidecar.vt.runtime_stall`로, thread들의 stack을 `sidecar.vt.stall_dump`로, 끝을 `sidecar.vt.runtime_resumed`로 기록한다.
- S50: `make test`가 record 검사 `soksak-records`를 실행하고, CI가 push된 각 commit message의 형식을 `soksak-commits`로 검사한다.
- S40.15: `@soksak/plugin-api`를 core release 0.0.11에서 받으므로 `make test`가 설치된 `soksak-events`로 Rust source의 emit site를 catalog와 대조하고, release workflow가 그 release에서 `sok`를 build한다.
- S51: `tests/events.test.mjs`의 manifest case가 `sidecar.json`의 replay input과 그 catalog 선언을 요구한다.
- S43: 앞 release의 event가 raster를 기다리는 동안 온 release를 거부하지 않고 그 event 뒤에 적용한다.
- S41.6: `sidecar.json`이 `replay.inputs`에 재생 입력 종류마다 event를 적는다.
- S41.2: `census.json`이 Rust source의 writer 진입점을 emitter로 선언하고, `make test`가 `--catalog vt-alacritty/events.json`으로 그 site를 catalog와 대조하며, catalog는 `sidecar.vt.session_open`의 field `cwd`와 `pid`를 선언한다.
- S41.5: event `screen`이 같은 화면의 frame 기록을 담은 event 파일의 `boot`인 `segment`를 담는다.
- S41.4: event `screen`이 `ch`와 boolean attribute를 가진 cell의 `lines` 대신 core의 screen message(frame 기록의 `sequence`, `rows`, `cols`, `cursor`, cell마다 `grapheme`, `width`, 해석된 `fg`와 `bg`, `attributes`)를 담고, raster 없이 보낸 화면도 frame 기록을 저장한다.
- S40.10: `make test`와 CI가 `census.json`으로 core의 census를 실행하고, thread의 panic은 오류 기록이며, 모든 이유 주석은 `default:` 또는 `silent:` 형태이고, catalog는 chain `input`을 `pty_write`까지 선언한다.
- S40.13: service는 `sidecar.json`에 `replay`로 선언한 replay 실행 파일 `soksak-vt-replay`를 낸다. 이 파일은 저장한 입력에서 session의 화면을 다시 만들고 frame 기록마다 hash를 출력한다.
- S40.12: session의 입력은 replay 입력(`sequence`와 `hex`를 가지고 text 사본이 없는 `pty_read`, `pty_write`, `resize`)이고 event `frame`은 `sequence`, `rows`, `cols`, 화면 `hash`를 가진 frame 기록이다.
- S40.11: `screen_hash`가 core의 화면 hash를 계산하고 golden vector를 재현한다.
- S40.7: 칸이 없는 raster, integration이 없는 shell, 적용할 수 없는 inline image 명령을 기록한다.
- S40.9: test가 event `consumed_wait`, `read_wait`, `output_blocked`를 일으키고 그 필드를 확인한다.
- S40.8: event `frame`은 모든 frame마다 표면, session, `sequence`, `size`, `raster`와 함께 저장한다. 화면의 hash는 core의 정의를 기다린다.
- S40.6: service의 중지와 끝(signal 또는 shutdown 요청을 담은 `session_stop`, `session_end`), 끊긴 client, session의 kill(ESRCH를 포함해 신호가 닿은 결과를 담은 `kill`), 출력 ring에서 나가는 chunk와 broadcast가 제거하는 attachment(`buffer_dropped`)는 event이고, panic한 client task는 오류 기록이다.
- S40.3: 응답 줄은 `surface`, `body` 옆에 요청의 `cids`를 싣고, 각 응답은 `ok`, `micros`, `<code>: <text>` 형태의 `error`를 가진 event `sidecar.vt.reply`다. headless session을 열지 못한 실패는 표면 이름을 가진다.
- S40.4: 요청 event는 요청 전체를 복제하거나 직렬화하지 않는다. 줄의 글을 빌려 쓰고 1,000,000 바이트를 넘는 줄은 head와 크기로 기록하며, writer는 1,048,576 바이트를 넘는 fields를 `truncated`와 함께 head로 저장한다.
- S40.5: `pty_write`와 `pty_read`의 hex는 lookup table로 만든다(8192 바이트 chunk에서 이전 할당 8211회, 지금은 32회 이하). `pty_read`는 policy가 class `io`를 저장할 때만 만들어 queue에 넣고, `log.open`이 policy를 적는다.
- S40.2: event writer의 실패는 event다. 거절 이유마다 별도의 `log.dropped`가 있고, 실패한 write는 그 줄을 잃은 뒤 다음 write가 성공하면 `log.dropped`로 기록하며, 실패한 rotation 단계와 늦은 flush 답은 위치 `event writer`의 오류 기록이다.
- S40.1: event 파일은 schema 2다. `log.open`이 `version`과 `policy`를 담고, `events::read_lines`는 다른 schema의 파일을 파일 이름과 찾은 번호를 담은 오류로 거부하며, golden fixture는 core의 것이다.
- S39: `sidecar.json`이 필드 `events`로 event catalog `events.json`을 가리키고, catalog는 패키지 `vt-alacritty` 안으로 옮겼으며, 패키지의 `files`가 그것을 담아 릴리스가 catalog를 나른다.
- S38: `vt-alacritty/events.json`이 service의 event 15개(layer, class, level, 필수 필드와 그 type, 설명)를 선언하고, `tests/events.test.mjs`와 `vt-core/tests/serve_events.rs`가 선언한 event마다 이를 이름 붙인 source가 있는지, source가 이름 붙인 event가 모두 선언되었는지, 실제 session의 event가 catalog를 만족하는지 검사한다.
- S37: service의 기록은 필드 `where`와 `text`를 가진 event `sidecar.vt.record.error`와 `sidecar.vt.record.info`이고, 표준 오류에는 process나 system이 쓰는 것만 남는다. `service_log`는 없앴고, 실패한 client 인증, 실패한 정리, 설치되지 않은 글꼴 family, 쓸 수 없는 trace 폴더는 event 파일의 기록이다.
- S36: performance trace의 event는 event 파일의 event `sidecar.vt.pty_write`, `pty_read`, `pty_eof`, `pty_read_error`, `session_open`, `session_exit`, `frame`, `consumed_wait`, `read_wait`, `output_blocked`, `request`, `session_start`, `client_connect`이고 항상 저장한다. 수준은 `pty_read`, `frame`, `consumed_wait`가 `debug`이고 나머지는 `info`다. 요청 줄의 `cids` 필드(문자열 목록이며 다른 값은 parse 오류로 답한다)는 event `request`와 `pty_write`의 줄 최상위에 쓰이고, `SessionPort::write`와 `PtyService::write`가 이를 받는다. 플래그 파일 `performance`와 모듈 `performance`는 없앴다.
- S35: service는 event를 event contract의 JSON line으로 `<log-dir>/vt-<boot>.jsonl`에 쓴다(폴더 mode 0700 안의 mode 0600 파일, 첫 줄 `log.open`, `seq`는 1부터, 100 MB에서 rotation하고 이전 파일 5개를 유지, 거절한 event는 `log.dropped`). 디렉터리는 새 필수 인자 `--log-dir <dir>`에서 받는다. 이 인자가 없으면 service는 시작을 거부하고, 값이 없는 인자, 반복한 인자, 모르는 인자는 오류다.
- S33: service의 표준 오류는 `<time> <level> sidecar <where>: <text>` 형식의 글 기록을 담고, 실패한 client 인증은 오류 기록이다.
- S32: PTY에 쓴 모든 바이트와 읽은 모든 바이트가 세션, 길이, 글, 16진수 바이트를 담은 trace event이고, event `request`는 요청 본문 전체를 담으며, event `session_open`, `pty_eof`, `pty_read_error`, `session_exit`는 세션의 수명을 기록하고, 여러 thread의 기록이 섞이지 않도록 기록을 한 번의 write로 쓴다.
- S31: performance trace가 event마다 service 폴더의 플래그를 읽는다. 그래서 trace가 꺼져 있을 때 맺은 연결도 host가 trace를 켠 순간부터 request와 frame event를 쓴다.
- S30: transfer image 검사는 지켜보는 IOSurface에 표시를 붙이고 그 표시로 판정한다. IOSurface id는 전역이라, 병렬 test가 놓인 image의 id를 받을 수 있기 때문이다. `make repeat PACKAGE=<package> COUNT=<n> [TEST=<name>]`이 test를 반복하고 실행마다 보고하며, `make test`가 rustfmt를 검사한다.
- S29: service의 `hello` 응답이 이 sidecar의 version인 `version`을 싣는다. 그래서 host는 실행 중인 다른 version의 service를 설치된 것과 구별한다.
- S28: 문서와 주석이 plugin, sidecar, release를 그 말로 부른다.

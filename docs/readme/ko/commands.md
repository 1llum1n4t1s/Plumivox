# 명령줄 옵션

`plumivox.exe`(macOS에서는 `plumivox`)의 옵션입니다. 옵션 없이 Setup 설치본을 터미널에서 실행하면 시작 가이드가 표시되고, 그 외에는 stdio MCP 서버가 실행됩니다.

| 옵션 | 용도 |
| --- | --- |
| `--stdio` | stdio MCP 서버 실행(Claude Code와 Codex가 사용) |
| `--setup [options]` | X 계정(설정 이름, 기본 계정, X 사용자 이름)을 대화형으로 등록 |
| `--login [--account NAME]` | 계정의 전용 프로필로 Chrome을 열어 X에 직접 로그인(창을 닫을 때까지 대기. macOS에서는 Cmd+Q로 Chrome을 종료할 때까지) |
| `--post-guard status` 또는 `clear [--account NAME \| --user NAME]` | 게시 일시 중지 확인 및 해제 |
| `--rejection-log on [--days N] \| off \| status \| show \| clear` | 가려 처리한 X의 거부 문구를 기간 한정으로 남기는 로컬 로그(기본값은 꺼짐) |
| `--update-apply` | 다른 Plumivox 프로세스가 실행 중이 아닐 때 내려받은 업데이트 적용(로그온 시 실행) |
| `--uninstall-setup [--apply]` | Setup 설치본의 등록 제거(먼저 계획을 확인한 뒤 `--apply` 추가) |
| `--version` | 버전 표시 |
| `--help` | 사용자의 언어로 사용법 표시 |

`--setup`의 옵션:

| 옵션 | 용도 |
| --- | --- |
| `--check` | 설정, 프로필 폴더, Chrome 위치를 로컬에서 확인. Chrome은 시작하지 않으며 네트워크 접근도 없음 |
| `--login` / `--no-login` | 계정을 추가한 직후 로그인하거나 방법만 표시(기본값: 묻기) |
| `--settings-path <path>` | 이 설정 파일을 사용(링크가 없는 절대 경로. Setup 설치 폴더는 거부됨) |
| `--account <name>` | 추가할 설정 이름(기본값 `main`) |
| `--default-account <name>` | 추가할 때 기록할 기본 계정 |
| `--set-default-account <name>` | 기본 계정만 변경 |

종료 코드: `--login`은 0(설정한 사용자로 로그인됨), 1(실패 또는 로그인되지 않음), 2(잘못된 인수), 3(다른 계정이거나 확인하지 못함)을 반환합니다. `--post-guard clear`는 표시된 이름(또는 `all`)을 입력하는 대화형 터미널이 필요합니다. 0은 성공, 1은 저장소 오류 또는 게시 진행 중, 2는 잘못된 인수·터미널이 아님·입력 불일치입니다. 이름에 X 사용자 이름이 포함된 설정은 `<user>`로 저장되며 `--user`로 해제해야 합니다. `plumivox --post-guard`, `--rejection-log`, MCP 서버는 `PLUMIVOX_STATE_DIR`을 공유해야 합니다. 표시 언어는 `PLUMIVOX_LANGUAGE`, 그다음 OS를 따릅니다(9개 언어. MCP 도구의 문구는 영어 그대로).

Plumivox에는 더 이상 관리형 프록시 옵션(`--proxy-daemon`, `--relay-log`, `--prepare-key`, `--private-key-path`, `--api-key`)이 없으며, 알 수 없는 인수로 거부됩니다.

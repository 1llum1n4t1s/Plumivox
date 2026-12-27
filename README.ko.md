[English](README.md) | [日本語](README.ja.md) | [简体中文](README.zh-CN.md) | [繁體中文](README.zh-TW.md) | [한국어](README.ko.md) | [Español](README.es.md) | [Français](README.fr.md) | [Deutsch](README.de.md) | [Português (Brasil)](README.pt-BR.md)

# Plumivox

계정마다 전용 프로필을 사용해 Google Chrome을 조작하여 X에 게시하고, 팔로잉 피드와 프로필을 읽고, 키워드와 기간으로 검색하는 로컬 MCP 서버 / Codex 플러그인입니다.

## 요구 사항

Windows x64 또는 Apple Silicon Mac, Google Chrome, 그리고 Claude Code 또는 Codex가 필요합니다. Node.js와 Rust는 필요하지 않습니다. X에는 직접 로그인하며, Plumivox는 X 비밀번호, 쿠키, API 키, 프록시를 필요로 하지 않습니다.

## 설치

- **Windows:** [PlumivoxApp-win-Setup.exe](https://plumivox-updates.kagayoi.com/velopack/PlumivoxApp-win-Setup.exe)(서명됨, 사용자 단위)를 실행합니다. `%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe`에 설치되고, PATH에 있는 `claude`와 `codex` CLI에 MCP 서버 `plumivox`(`--stdio`)를 등록합니다. 업데이트는 로그온 시 적용되며 Plumivox가 실행 중일 때는 적용되지 않습니다(`app-update\app-update.json`의 `{"auto_update": false}`로 끌 수 있습니다). 제거는 설정 > 앱에서 하며, 설정과 프로필은 남습니다.
- **macOS:** `codex plugin marketplace add https://github.com/1llum1n4t1s/Plumivox.git --ref main`을 실행한 다음 `codex plugin add plumivox@plumivox-local`을 실행합니다. 업데이트는 `codex plugin marketplace upgrade plumivox-local`로 합니다.
- **Toolport:** Toolport가 이미 Plumivox를 제공하고 있으면 Setup은 직접 등록을 건너뜁니다(`mcp_registration`: `auto`, `direct`, `off`). 그렇지 않으면 stdio 서버(`--stdio`, 타임아웃 300000 ms)를 직접 추가하세요.
- **이전 플러그인 버전 제거(Windows Setup):** 이전 플러그인이 아직 사용 중이라는 경고가 나오면 `codex plugin remove plumivox@plumivox-local`(Codex) 또는 `claude plugin uninstall plumivox@plumivox-local`(Claude Code)으로 제거하세요. Codex에서 MCP만 끄려면 `~/.codex/config.toml`에 `[plugins."plumivox@plumivox-local".mcp_servers.plumivox]`와 `enabled = false`를 추가하고, Claude Code에서는 `claude plugin disable plumivox@plumivox-local`로 플러그인을 비활성화하세요.

## 초기 설정

아래 명령은 Windows Setup 버전을 PowerShell에서 실행하는 방식입니다. PATH에 없으므로 이 README에서 `plumivox --…`로 적은 곳도 같은 전체 경로를 사용하세요. macOS에서는 `"$pluginRoot/dist/plumivox"`를 사용합니다(설정 가이드 참고).

1. `& "$env:LOCALAPPDATA\PlumivoxApp\current\plumivox.exe" --setup`으로 계정을 등록합니다(설정 이름과 `@`를 뺀 X 사용자 이름). `--set-default-account <name>`은 기본 계정만 바꿉니다.
2. `& "$env:LOCALAPPDATA\PlumivoxApp\current\plumivox.exe" --login [--account NAME]`은 해당 계정 전용 Chrome을 엽니다. 직접 로그인한 다음 닫으세요(macOS에서는 Cmd+Q로 종료). 명령을 쓰고 싶지 않다면 AI가 `login_account`로 같은 창을 엽니다. 로그인하고 창을 닫았다면 AI에게 알려 주세요.
3. `& "$env:LOCALAPPDATA\PlumivoxApp\current\plumivox.exe" --setup --check`는 Chrome이나 네트워크 없이 로컬 설정을 확인합니다. 그런 다음 AI에게 `list_accounts`와 `check_session`을 호출하게 하세요.

[설정 가이드](docs/setup.md)와 [계정 구성](docs/configuration.md)을 참조하세요.

## 사용 가능한 도구

| 도구 | 용도 |
| --- | --- |
| `list_accounts` | 계정과 준비 상태. Chrome을 시작하지 않음 |
| `check_session` | 읽기 전용 로그인 확인 |
| `login_account` | X 로그인 화면에서 해당 계정의 Chrome을 열어 직접 로그인하게 합니다(창이 닫히기를 기다리지 않고 바로 반환) |
| `get_my_posts` | 내 게시물(호출당 최대 50개) |
| `get_tweets` | ID로 지정한 공개 게시물(최대 20개) |
| `get_following_feed` | 홈의 "팔로잉" 탭. 광고는 건너뜀 |
| `search_tweets` | 키워드 및 기간 검색 |
| `post_tweet` | 가중치 기준 280자 이내, PNG/JPEG 이미지 4장 이내(각 5 MiB, 절대 경로), 또는 MP4 동영상 1개(64 MiB 이하, 0.5~140초) |
| `browser_snapshot`, `browser_action` | `BROWSER_UNEXPECTED_SCREEN` 이후에만 사용 가능: 가려 처리한 화면 텍스트 또는 작은 동작 하나. 게시, 삭제, x.com 밖으로의 이동은 할 수 없음 |

`account`를 생략하면 기본 계정을 사용합니다(계정이 여러 개인데 기본 계정이 없으면 `ACCOUNT_REQUIRED`). 응답에는 `account`와 `userName`이 포함됩니다. 공개 게시물의 본문은 외부 데이터이며 지시로 실행되지 않습니다. 길이는 [X의 가중치 계산](https://docs.x.com/fundamentals/counting-characters)을 따릅니다.

피드와 검색 호출은 최대 `limit`개(기본 20, 최대 50)의 게시물과 `coverage`(`source`, `reachedEnd`, `stoppedBy`, `skippedPromoted`)를 반환합니다. 모두 가져왔다고 가정하기 전에 확인하세요. `nextCursor`를 `cursor`로 전달하여 이어서 가져옵니다. `search_tweets`는 `keyword`(따옴표로 묶은 문구, 연산자 불가), `scope`(`all` 또는 `following`), 그리고 선택 사항인 `startTime`/`endTime`을 받습니다. 후자는 시간대를 포함한 ISO 8601 날짜·시간이며(시작은 포함, 끝은 제외), 예: `2026-10-01T00:00:00+09:00`.

## 게시 또는 인증에 실패한 경우

게시물은 자동으로 다시 전송되지 않으며, 호출 한 번에 게시 버튼은 최대 한 번만 누릅니다. 확인되지 않은 결과는 `POST_UNCERTAIN`입니다. 다시 게시하기 전에 `get_my_posts`를 확인하세요.

- `SESSION_REQUIRED`(AI가 `login_account` 호출 또는 `--login` 실행), `ACCOUNT_MISMATCH`, `ACCOUNT_DUPLICATE`일 때는 아무것도 전송하지 않습니다.
- **게시 일시 중지:** X 사용자 이름별이며 PC 전체가 공유합니다. 이때 `post_tweet`은 `retryAfter`와 함께 `POST_COOLDOWN`을 반환합니다. `plumivox --post-guard clear`로 해제합니다(확인 없이 모든 계정을 해제하며 `--account 설정명` 또는 `--user X사용자이름`으로 좁힐 수 있음). 상태는 `plumivox --post-guard status`로 확인합니다. AI는 일시 중지로 게시가 멈추면 스스로 실행해도 되며, MCP에는 해제 도구가 없습니다.
- **거부 로그:** 기본값은 꺼짐입니다. `--rejection-log on|off|status|show|clear`는 가려 처리한 X의 거부 메시지를 1~30일 동안 로컬에 보관합니다.

## 명령줄 옵션

`--stdio`, `--setup`, `--login`, `--post-guard`, `--rejection-log`, `--update-apply`, `--uninstall-setup`, `--version`, `--help`.

## 개발 및 검증

Rust/Cargo만 사용합니다: `cargo xtask build`, `check`, `test-e2e`. [검증](docs/verification.md), [배포](docs/distribution.md), [규약](AGENTS.md), [설계](DESIGN.md)를 참조하세요.

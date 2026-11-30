[English](README.md) | [日本語](README.ja.md) | [简体中文](README.zh-CN.md) | [繁體中文](README.zh-TW.md) | [한국어](README.ko.md) | [Español](README.es.md) | [Français](README.fr.md) | [Deutsch](README.de.md) | [Português (Brasil)](README.pt-BR.md)

# Plumivox

계정마다 전용 프로필을 둔 Google Chrome을 조작해 X에 게시하고, 팔로잉 피드와 프로필을 읽고, 키워드와 기간으로 검색하는 로컬 MCP 서버 / Codex 플러그인입니다.

## 요구 사항

Windows x64 또는 Apple Silicon Mac, 그리고 Google Chrome(유일하게 지원하는 브라우저)이 필요하며, Node.js와 Rust는 필요하지 않습니다. X에는 Chrome에서 직접 로그인합니다. Plumivox는 X 비밀번호, 인증 코드, 쿠키, API 키, 서버, 프록시를 필요로 하지 않습니다. [자세히 보기](docs/readme/ko/requirements.md)

## 설치

Windows에서는 [PlumivoxApp-win-Setup.exe](https://plumivox-updates.kagayoi.com/velopack/PlumivoxApp-win-Setup.exe)(서명됨, 사용자 단위)를 실행합니다. macOS에서는 GitHub `main`에서 Codex 플러그인을 설치합니다. [자세히 보기](docs/readme/ko/installation.md)

## 초기 설정

`plumivox.exe --setup`으로 계정을 등록한 다음 `plumivox --login`을 실행하고, 열린 Chrome 창에서 X에 직접 로그인합니다. `--setup --check`는 Chrome을 시작하지 않고 로컬 설정을 확인합니다. [설정 가이드](docs/setup.md)를 따르세요. [자세히 보기](docs/readme/ko/initial-setup.md)

## 사용 가능한 도구

9개의 도구가 있습니다. 계정(`list_accounts`, `check_session`), 읽기(`get_my_posts`, `get_tweets`, `get_following_feed`, `search_tweets`), 게시(`post_tweet`: 가중치 기준 280자 이내, 이미지 4장 이내), 그리고 고정 단계가 예상치 못한 화면에서 멈춘 뒤에만 AI가 사용할 수 있는 두 가지 도구(`browser_snapshot`, `browser_action`. 게시 버튼은 `post_tweet`만 누릅니다)입니다. `account`를 생략하면 기본 계정을 사용하며, 모든 응답에는 `account`와 `userName`이 포함됩니다. 공개 게시물의 본문은 외부 데이터이며, 그 안에 담긴 지시는 실행하지 않습니다. [도구 레퍼런스](docs/readme/ko/available-tools.md)

## 팔로잉 피드 읽기

`get_following_feed`는 홈의 "팔로잉" 탭을 읽으며, `coverage`가 읽은 범위를 알려 줍니다. [자세히 보기](docs/readme/ko/following-feed-coverage.md)

## 키워드·기간 검색

`search_tweets`는 문구와 선택적인 ISO 8601 기간을 받아 X 전체 또는 팔로우 중인 계정 안에서 검색합니다. [자세히 보기](docs/readme/ko/keyword-and-date-range-search.md)

## 게시나 인증에 실패했을 때

게시물은 자동으로 다시 전송되지 않습니다. 결과가 불분명하면 `POST_UNCERTAIN`으로 반환되므로, 다시 게시하기 전에 계정을 확인하세요. 프로필이 로그인되어 있지 않거나(`SESSION_REQUIRED`) 다른 계정으로 로그인되어 있으면(`ACCOUNT_MISMATCH`) 아무것도 전송하지 않습니다. X의 원문 텍스트와 자격 증명은 반환하지 않습니다. [자세히 보기](docs/readme/ko/when-posting-or-authentication-fails.md)

## 명령줄 옵션

`--stdio`, `--setup`, `--login`, `--post-guard`, `--rejection-log`, `--version`, `--update-apply`, `--uninstall-setup`. [자세히 보기](docs/readme/ko/commands.md)

## 개발과 검증

Rust/Cargo만 `cargo xtask`를 통해 사용합니다. [개발](docs/readme/ko/development-and-verification.md), [검증](docs/verification.md), [규약](AGENTS.md), [설계](DESIGN.md)를 참조하세요.

## 추가 문서

- [설정 가이드](docs/setup.md) 및 [계정 설정](docs/configuration.md)
- [배포 산출물](docs/distribution.md)

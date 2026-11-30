# 설치

## Windows: Setup으로 설치(권장)

1. [PlumivoxApp-win-Setup.exe](https://plumivox-updates.kagayoi.com/velopack/PlumivoxApp-win-Setup.exe)를 다운로드해 실행합니다. 사용자 단위로 설치되며 관리자 권한이 필요하지 않습니다. Setup은 작성자가 코드 서명했습니다(`Open Source Developer Yuichiro Shinozaki`).
2. `%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe`에 설치되며, `claude`와 `codex` CLI가 PATH에 있으면 MCP 서버 `plumivox`(인수 `--stdio`)를 Claude Code(사용자 단위)와 Codex에 자동으로 등록합니다. CLI를 찾지 못했다면 나중에 설치하세요. 등록은 다음 로그온 때 또는 시작 메뉴에서 Plumivox를 실행할 때 이루어집니다.
3. 설치 직후에 표시되는 안내를 따라, 터미널에서 `"%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe" --setup`을 실행해 Chrome에서 X에 로그인하는 과정을 포함한 [초기 설정](initial-setup.md)을 마칩니다. 새 세션부터 Claude Code와 Codex에서 Plumivox를 사용할 수 있습니다.

## 플러그인으로 설치(macOS / 기존 방식)

Setup 배포가 시작되기 전까지 macOS(Apple Silicon)에서는 이 방법을 사용합니다. Windows에서도 계속 동작합니다.

GitHub 저장소의 `main` 최신 커밋에서 설치합니다. 개발용 클론을 참조하지 않으며, 태그나 커밋 SHA에 고정되지도 않습니다.

```powershell
codex plugin marketplace add https://github.com/1llum1n4t1s/Plumivox.git --ref main
codex plugin add plumivox@plumivox-local
```

`plumivox-local`은 마켓플레이스 식별자입니다. 플러그인에는 Windows x64용 `dist/plumivox.exe`와 Apple Silicon Mac용 `dist/plumivox`(ARM64)가 들어 있으므로, 의존성을 설치하거나 MCP 설정을 직접 추가할 필요가 없습니다. 개발용 CI는 검증된 산출물을 Cloudflare R2에 저장합니다. [산출물 보관과 가져오기 절차](../../distribution.md)는 개발자용이며, 플러그인 사용자에게 R2 설정은 필요하지 않습니다.

업데이트하려면 `main`의 최신 상태를 가져온 뒤 Codex를 다시 시작해 불러옵니다. 목록의 `installed`에서 버전을 확인하세요. 이미 설치된 플러그인에는 `add`를 다시 실행하지 마세요.

```powershell
codex plugin marketplace upgrade plumivox-local
codex plugin list --marketplace plumivox-local --json
```

GitHub에서 등록하고 업데이트하는 방법은 [Codex 플러그인 문서](https://developers.openai.com/plugins/build/plugins#add-a-marketplace-from-the-cli)를 참조하세요.

## 업데이트와 제거(Windows Setup)

업데이트는 자동입니다. MCP 서버가 실행되는 동안 R2(`https://plumivox-updates.kagayoi.com/velopack/`)에서 새 버전을 내려받고, 컴퓨터 로그온 시 Plumivox가 실행 중이 아닐 때만 적용합니다. 실행 중이면 업데이트는 다음 로그온까지 기다리며, 강제로 종료되는 프로세스는 없습니다. 적용하기 전에 서명자를 검증합니다. 자동 업데이트를 끄려면 `%LOCALAPPDATA%\Kagayoi\Plumivox\app-update\app-update.json`을 `{"auto_update": false}`로 설정합니다. 활동은 같은 폴더의 `app-update.log`에 기록됩니다.

제거하려면 설정 > 앱에서 Plumivox를 선택합니다. 이 설치를 가리키는 Claude Code와 Codex의 `plumivox` 등록과 로그온 업데이트 등록만 제거됩니다. 설정과 프로필 데이터 폴더(전용 Chrome 프로필을 포함한 `%LOCALAPPDATA%\Kagayoi\Plumivox`)는 그대로 남으며, Toolport의 `plumivox` 서버도 그대로이므로 직접 제거하세요. 등록만 먼저 제거하려면 `plumivox.exe --uninstall-setup`으로 계획을 확인한 뒤 `--uninstall-setup --apply`로 실행합니다.

## 플러그인에서 Setup으로 이전하기

Setup은 이전 플러그인의 `dist` 등을 가리키는 같은 이름의 `plumivox` 등록을 설치 위치를 가리키는 등록으로 교체합니다. 플러그인 자체가 제공하는 MCP 서버(`plumivox@plumivox-local`)는 별개의 등록이므로, 두 경로로 Plumivox가 시작되지 않도록 플러그인을 끄거나 제거하세요. Codex에서는 아래와 같이 `enabled = false`를 추가하거나(또는 플러그인을 제거하고), Claude Code에서는 `/plugin`에서 비활성화하거나 제거합니다. Codex는 플러그인의 MCP보다 같은 이름의 등록을 우선하지만, Claude Code는 둘 다 시작할 수 있습니다.

Setup은 Codex나 Claude Code의 설정, Toolport 등록을 절대 수정하지 않고 경고만 표시합니다(Plumivox를 실행할 때 표시되는 안내, `app-update.log`, 그리고 `app-update\setup-registration.json`의 `legacyPlugins`).

## Toolport로 Plumivox 사용하기

MCP 서버만 Toolport에 등록할 수 있습니다. Plumivox는 Toolport 등록을 수정하지 않으므로 이 stdio 서버를 직접 추가하세요. 개발용 클론이나 버전이 붙은 설치 캐시는 사용하지 마세요.

- 이름: `plumivox`
- 명령: Setup 버전: `%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe`(전개된 경로. `current`는 업데이트해도 그대로입니다. 복사본은 업데이트되지 않으므로 실행 파일을 다른 곳에 복사하지 마세요). 플러그인 버전: `<가져온 루트>/dist/plumivox.exe`(Windows) 또는 `<가져온 루트>/dist/plumivox`(macOS). 루트는 `codex plugin marketplace list`에서 `plumivox-local`에 대해 표시됩니다
- 인수: `--stdio`
- 작업 디렉터리: 홈 디렉터리
- 요청 제한 시간: 300000밀리초(브라우저 읽기는 시간이 걸릴 수 있습니다)

Codex가 사용하는 Toolport 프로필에서 활성화하고, `server="plumivox"`로 `toolport_search_tools`를 실행해 9개의 도구를 확인한 다음 `list_accounts`를 호출하고, 그 후에 직접 연결을 끕니다. 플러그인 버전에서는 설정 스킬을 위해 플러그인을 켠 상태로 두고, Codex의 `config.toml`에 다음을 추가한 뒤 Codex를 다시 시작합니다.

```toml
[plugins."plumivox@plumivox-local".mcp_servers.plumivox]
enabled = false
```

플러그인 버전을 업데이트하려면 먼저 실행 파일이 잠기지 않도록 Toolport에서 `plumivox`를 비활성화하고, `codex plugin marketplace upgrade plumivox-local`을 실행한 뒤 다시 활성화합니다.

### 직접 등록 건너뛰기(Setup 버전)

클라이언트별(Claude Code `~/.claude.json`, Codex `~/.codex/config.toml`)로, Setup은 Toolport 게이트웨이가 등록되어 있고 존재하며, 그 게이트웨이의 프로필에 `command`의 파일 이름(대소문자 무시, `.exe` 제외)이 `plumivox`이고 `--stdio`로 실행되는 활성화된 서버가 Toolport 레지스트리에 있을 때에만 직접 등록을 건너뜁니다. 판단할 수 없을 때는 Setup이 직접 등록합니다. 사용자가 제거한 클라이언트나 Toolport에서 비활성화한 서버를 Setup이 다시 추가하는 일은 없고, 직접 등록을 제거하는 일도 없습니다. 나중에 Toolport를 추가했다면 `codex mcp remove plumivox`와 `claude mcp remove plumivox --scope user`로 직접 제거하세요.

그 Toolport 서버가 이 Setup과 다른 실행 파일(이전 플러그인의 `dist`, 복사본 등)을 실행하는 경우에도 Setup은 직접 등록을 건너뛰지만, 시작 안내와 `app-update.log`에 경고를 표시합니다. 명령을 `%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe`로 바꾸면 다음 시작 때 경고가 사라집니다. Codex에서는 직접 등록이 이전 플러그인의 MCP를 억제하는 역할을 하므로, Setup이 이를 건너뛰었는데 이전 플러그인이 아직 활성화되어 있으면 Plumivox가 두 번 시작될 수 있습니다. 플러그인을 비활성화하거나 제거하세요.

데이터 폴더의 `app-update\app-update.json`에서 `mcp_registration`을 설정합니다.

| 값 | 동작 |
|---|---|
| `auto`(기본값) | Toolport가 Plumivox를 제공하면 건너뜁니다. |
| `direct` | 항상 직접 등록합니다. |
| `off` | 등록을 자동으로 추가하지 않습니다. 제거할 때는 여전히 등록을 지웁니다. |

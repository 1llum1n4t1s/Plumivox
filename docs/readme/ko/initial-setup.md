# 초기 설정

Plumivox는 계정마다 전용 프로필을 둔 Chrome으로 읽고 게시합니다. 설정은 두 부분으로 이루어집니다. 계정을 등록하는 것, 그리고 그 Chrome에서 X에 직접 로그인하는 것입니다. 비밀 정보가 대화를 거치는 일은 없습니다. 전체 절차는 [설정 가이드](../../setup.md)를 참조하세요.

## 1. 계정 등록

`plumivox.exe --setup`을 실행합니다(Setup 설치본에서는 `"%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe" --setup`, 플러그인에서는 함께 제공되는 `dist/plumivox.exe` 또는 `dist/plumivox`). Claude Code나 Codex에 "Plumivox를 설정해 줘"라고 요청하면 함께 제공되는 `setup-plumivox` 스킬이 안내해 줍니다. 다음을 순서대로 묻습니다.

1. 계정 설정 이름(기본값 `main`). 설정에 붙이는 이름이며, X 사용자 이름이 아닙니다.
2. 기본 계정. 이미 설정이 있고 기본 계정이 없을 때만 묻습니다. 첫 번째 계정은 자동으로 기본 계정이 됩니다.
3. X 사용자 이름(`@` 제외, 영문자·숫자·밑줄 1~15자).
4. 지금 Chrome을 열어 로그인할지 여부(`--login`은 묻지 않고 시작하고, `--no-login`은 방법만 표시합니다).

같은 X 사용자 이름을 다른 설정 이름으로 등록하면 거부되며(`USER_DUPLICATE`), 기존 설정을 덮어쓰는 일은 없습니다. 나중에 기본 계정만 바꾸려면 `--setup --set-default-account <name>`을 실행합니다.

## 2. X에 로그인

`plumivox --login [--account NAME]`은 해당 계정의 전용 프로필로 X 로그인 페이지를 연 Chrome 창을 엽니다. 사용자 이름, 비밀번호, 2단계 인증 코드는 그 창에서 직접 입력합니다. 입력하는 동안 Plumivox는 브라우저에 연결하지 않고, 사용자가 Chrome 창을 닫을 때까지 시간 제한 없이 기다린 뒤, 창 없이 한 번만 로그인된 계정이 설정한 사용자인지 확인합니다. 이 Chrome은 디버깅 포트 없이 시작합니다. X가 디버깅 포트가 있는 브라우저에서는 전화번호·비밀번호 본인 확인을 통과시키지 않았기 때문입니다. macOS에서는 마지막 창을 닫아도 Chrome이 종료되지 않으므로 Cmd+Q로 종료하세요. 같은 프로필을 다른 Chrome이 사용 중이면 닫은 뒤 다시 실행하세요. 로그인 상태는 전용 프로필에 남습니다.

다른 계정으로 로그인했다면 `--login`은 종료 코드 3으로 끝납니다. 해당 프로필의 Chrome에서 로그아웃한 뒤 `--login`을 다시 실행하세요. 종료 코드: 0은 설정한 사용자로 로그인됨, 1은 실패 또는 로그인되지 않음, 2는 잘못된 인수, 3은 다른 계정이거나 확인하지 못함입니다. 세션이 나중에 만료되면 `--login`을 다시 실행하세요.

## 3. 게시하지 않고 확인

`plumivox --setup --check`는 설정 파일, 계정과 사용자 이름, 프로필 폴더, Google Chrome 위치, 파일 권한을 확인합니다. Chrome을 시작하지 않고, 네트워크를 사용하지 않으며, 게시도 로그인도 하지 않습니다. 로그인 자체를 확인하려면 MCP 클라이언트를 다시 시작한 뒤 AI에게 `list_accounts`(`browserProfile`이 `present`여야 합니다)와 `check_session`(`signedIn: true`와 `userMatches: true`를 반환해야 합니다)을 호출하게 하세요. `check_session`은 백그라운드 Chrome에서 X 홈 페이지를 열었다가 닫을 뿐이며, 아무것도 게시하지 않습니다.

## 설정이 저장되는 곳

저장되는 것은 `user_name`과 기본 계정뿐입니다. 설정 파일은 Windows에서는 `%LOCALAPPDATA%\Kagayoi\Plumivox\settings.json`, macOS에서는 `~/Library/Application Support/Kagayoi/Plumivox/settings.json`입니다. `~/dev/Secret/secrets.json`이 있으면 그것을 사용하며, `PLUMIVOX_SECRETS_FILE`로 다른 파일을 지정할 수 있습니다. 우선순위 규칙은 [설정](../../configuration.md)을 참조하세요.

이전 버전의 `twitterapi_io` 섹션이 있고 `x_accounts`가 없으면, setup은 거기서 설정 이름, 사용자 이름, 기본값만 복사합니다. Plumivox는 더 이상 그 섹션을 사용하지 않고, 비밀 값을 읽지도 않으며, 그 섹션이나 오래된 파일을 삭제하지도 않습니다. 필요 없는 것은 직접 제거하세요.

## 여러 계정

계정마다 고유한 X 사용자 이름과 고유한 Chrome 프로필(사용자 이름에서 따온 이름)이 있으므로 로그인 상태가 섞이지 않습니다. X 사용자 이름이 같은 설정 두 개는 `ACCOUNT_DUPLICATE`로 거부되며 아무것도 전송되지 않습니다. 프로필이 다른 X 계정으로 로그인되어 있으면 읽기와 게시가 `ACCOUNT_MISMATCH`로 멈춥니다. Chrome에서 로그아웃하고 `--login`으로 설정한 사용자로 다시 로그인하세요.

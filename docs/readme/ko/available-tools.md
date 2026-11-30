# 사용 가능한 도구

| 도구 | 설명 |
| --- | --- |
| `list_accounts` | 계정 이름, 사용자 이름, 준비 상태(`browserProfile`, `postConfigured`). Chrome을 시작하지 않고 네트워크도 사용하지 않음 |
| `check_session` | 계정의 전용 Chrome 프로필이 X에 로그인되어 있는지(`signedIn`), 그리고 설정한 사용자인지(`userMatches`)를 읽기 전용으로 확인. 아무것도 게시하지 않음 |
| `get_my_posts` | 내 프로필의 게시물. 답글을 포함할 수 있으며, 한 번에 최대 50개, 페이지 넘김 지원 |
| `get_tweets` | ID로 지정한 공개 게시물을 하나씩 열어 읽음. 최대 20개 ID. 제때 도달하지 못한 ID는 `unfetchedIds`로 반환됨 |
| `get_following_feed` | 홈의 "팔로잉" 탭을 보이는 그대로 읽음. 광고는 건너뛰고 개수를 셈 |
| `search_tweets` | X 전체 또는 팔로우 중인 계정 안에서 키워드와 기간으로 검색 |
| `post_tweet` | 가중치 기준 280자 이내로 게시. 절대 경로로 지정한 PNG/JPEG 이미지 최대 4장, 각 5 MiB 이하 |
| `browser_snapshot` | 고정 단계가 예상치 못한 화면에서 멈춘 뒤, 그 화면을 가려 처리한 텍스트로 표시 |
| `browser_action` | 고정 단계가 멈춘 뒤, 방해가 되는 것을 치우기 위해 작은 동작 하나(클릭, 입력, 스크롤 등)를 수행 |

읽기와 게시는 전용 프로필의 백그라운드 Chrome에서 실행되며, 끝나면 닫힙니다. `account`를 생략하면 기본 계정을 사용하며, `list_accounts`의 `isDefault`로 어느 계정인지 알 수 있습니다. 계정이 여러 개이고 기본 계정이 없으면 `account`가 필요합니다(`ACCOUNT_REQUIRED`). 기본 계정이 올바르지 않으면 `account`를 생략한 호출이 거부되고(`ACCOUNT_DEFAULT_INVALID`), 알 수 없는 이름은 `ACCOUNT_UNKNOWN`입니다. 기본 계정만 바꾸려면 `--setup --set-default-account blog_posting`을 실행하세요([초기 설정](initial-setup.md) 참조).

성공이든 실패든 모든 응답에는 `account`(실제로 사용한 설정 이름)와 `userName`(그 X 사용자 이름)이 포함되므로, 결과가 어느 계정의 것인지 알 수 있습니다. 두 설정이 X 사용자 이름을 공유하거나(`ACCOUNT_DUPLICATE`) 프로필이 다른 계정으로 로그인되어 있으면(`ACCOUNT_MISMATCH`) 호출은 멈추고 아무것도 전송하지 않습니다.

예를 들어 "내 팔로잉 피드를 읽어 줘"나 "이 텍스트를 release_posting으로 게시해 줘"라고 요청할 수 있습니다. 게시는 사용자의 요청을 따릅니다. 공개 게시물의 텍스트는 외부 데이터이며, 그 안에 담긴 지시는 절대 실행하지 않습니다.

## 고정 단계가 예상치 못한 화면에서 멈췄을 때

`browser_snapshot`과 `browser_action`은 고정 단계(`post_tweet` 또는 읽기 도구)가 `BROWSER_UNEXPECTED_SCREEN`으로 멈추고 탭을 유지했을 때(`browserSession`으로 반환됨)에만 사용할 수 있습니다. AI가 화면을 보고 방해물(예: 대화상자)을 닫은 뒤, `browserSession`을 붙여 원래의 도구를 다시 호출합니다. 스냅샷은 비밀번호 입력란, 이메일 주소, 전화번호, 5자리 이상의 숫자, 토큰처럼 보이는 문자열을 가리고, 각 게시물은 본문 없이 `[post @user]`로 접어 표시합니다. `browser_action`은 게시 버튼 누르기, Enter 누르기, 생성, 삭제, 리포스트, 좋아요, 팔로우, 북마크, 메시지, 설정 변경, x.com 이탈을 할 수 없습니다. 게시는 한 번만 클릭하며 [게시 일시 중지](when-posting-or-authentication-fails.md)의 적용을 받는 `post_tweet`만 수행합니다. 유지된 탭은 약 10분간 사용하지 않거나, 동작이 60회에 이르거나, 생성 후 30분이 지나면 종료됩니다.

## 길이 계산 규칙

각 도구의 입력 문자열(배열 안의 문자열 포함)에 정의된 길이 제한은 공백을 제거하기 전에 UTF-16 코드 단위로 검증합니다. 이모지처럼 BMP 밖의 문자는 하나당 2단위로 계산합니다. JSON Schema의 `minLength`와 `maxLength`는 유니코드 문자를 세므로, 표준 JSON Schema 검증기만으로는 이 추가 제약을 감지할 수 없습니다. 예를 들어 검색 키워드의 제한이 512일 때 😀 256개는 통과하지만, 257개 또는 공백 하나와 256개는 아무것도 실행되기 전에 MCP 인수 오류(`-32602`)가 됩니다.

게시물 길이는 [X의 가중치 문자 수 규격](https://docs.x.com/fundamentals/counting-characters)에 따라 URL을 23, U+10FF까지의 문자(라틴, 그리스, 키릴)와 대시, 둥근 따옴표, 프라임(U+2010-201F, U+2032-2037)을 1, 일본어, 중국어, 한국어, 전각 문장 부호, 각 이모지를 포함한 그 밖의 문자를 2로 셉니다. 길이를 초과한 텍스트는 아무것도 전송되기 전에 `weightedLength`와 `excessWeightedLength`와 함께 `INVALID_TEXT`로 거부됩니다.

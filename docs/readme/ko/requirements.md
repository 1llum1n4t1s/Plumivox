# 요구 사항

- Windows x64 또는 Apple Silicon Mac(macOS ARM64). MCP 서버 자체는 Rust로 작성된 네이티브 실행 파일이므로 Node.js나 Rust를 설치할 필요가 없습니다.
- Google Chrome. 유일하게 지원하는 브라우저입니다(없으면 호출이 `BROWSER_UNAVAILABLE`로 실패합니다). Plumivox는 계정마다 별도의 폴더(전용 프로필)를 사용하므로, 평소 사용하는 Chrome의 로그인 상태와 확장 프로그램은 건드리지 않습니다.
- MCP 클라이언트로 Claude Code 또는 Codex.
- 로그인할 수 있는 X 계정. `plumivox --login`으로 Plumivox가 여는 Chrome 창에서 직접 로그인합니다.
- Windows와 macOS의 초기 설정은 함께 제공되는 실행 파일을 사용합니다. PowerShell 7(`pwsh`)은 필요하지 않습니다.

Plumivox는 X 비밀번호, 인증 코드, 쿠키를 필요로 하거나 보관하거나 요구하지 않으며, API 키, 서드파티 API 계약, 서버, 프록시도 필요로 하지 않습니다. 읽기와 게시는 창이 없는 백그라운드 Chrome에서 실행되며, 끝나면 닫힙니다.

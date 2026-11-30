# 개발과 검증

개발, 빌드, 테스트에 Node.js는 필요하지 않습니다. `cargo xtask build`, `cargo xtask check`, `cargo xtask test-e2e`를 통해 Rust/Cargo만 사용하세요. 브라우저 흐름은 가짜 Chrome으로 검증하므로, 어떤 테스트도 x.com이나 실제 Chrome 프로필을 건드리지 않습니다. 이전 Node 실행기를 지정한 등록은 [설치](installation.md)에 설명된 네이티브 시작 방식으로 바꾸세요.

Windows에서 `cargo xtask build`는 Sigilune(Certum SimplySign 클라우드 서명)으로 서명하고 서명을 검증한 뒤 `dist/plumivox.exe`를 갱신합니다. 배포 CI도 Windows 산출물을 저장하기 전에 Sigilune으로 서명합니다. 서명에 필요한 개발 머신 설정과 CI Secrets는 [배포 산출물](../../distribution.md)을 참조하세요. Windows Setup은 `cargo xtask velopack-pack`으로 패키징하며, 실제 설치를 건드리지 않고 `cargo xtask test-setup-velopack-e2e`로 격리된 환경에서 검증합니다. 배포는 `distribution.yml`의 Setup 배포 작업으로만 수행되며, 이 작업은 `main` 커밋에 붙인 경량 `v<version>` 태그를 푸시하면 시작됩니다.

[개발자용 빌드 및 검증 절차](../../verification.md), [작업 규약](../../../AGENTS.md), [시스템 설계](../../../DESIGN.md)를 참조하세요.

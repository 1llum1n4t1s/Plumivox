# 開發與驗證

開發、建置與測試都不需要 Node.js。僅使用 Rust/Cargo，透過 `cargo xtask build`、`cargo xtask check` 與 `cargo xtask test-e2e`。瀏覽器流程使用偽造的 Chrome 進行驗證，因此沒有任何測試會接觸 x.com 或你真實的 Chrome 設定檔。請把任何指定了舊版 Node 啟動器的註冊，改為[安裝](installation.md)中所述的原生啟動方式。

在 Windows 上，`cargo xtask build` 會在使用 Sigilune（Certum SimplySign 雲端簽署）完成簽署與簽章驗證後更新 `dist/plumivox.exe`。發佈 CI 在儲存之前，也會用 Sigilune 對 Windows 產物簽署。簽署所需的開發機設定與 CI Secrets，請參閱[發佈產物](../../distribution.md)。Windows Setup 以 `cargo xtask velopack-pack` 封裝，並以 `cargo xtask test-setup-velopack-e2e` 在隔離環境中驗證，不會動到真實安裝。發佈只由 `distribution.yml` 的 Setup 發佈作業執行，該作業在 `main` 的某個提交上推送輕量 `v<version>` 標籤時啟動。

請參閱[給開發者的建置與驗證程序](../../verification.md)、[作業慣例](../../../AGENTS.md)與[系統設計](../../../DESIGN.md)。

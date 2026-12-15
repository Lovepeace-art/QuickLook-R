# 更新日志（CHANGELOG）

> 完整历史发布见 **GitHub Releases**（tag：`v1.8.2` … `v1.15.13`）。下方只记录仓库内的工程化变更。

## 1.15.13（2026-12-16）— 今晚汇总：七条反馈 + 图片缩放平滑动画

本次更新汇总今晚的反馈修复与图片缩放体验优化。

- 新增「图片缩放动画」设置：默认开启，图片滚轮缩放以 480ms 平滑过渡；关闭后每档 1.1× 一步到位。
- 新增「隐藏系统托盘」设置：隐藏托盘图标，并说明恢复方式（设置 `hide_tray=false` 重启，或运行 `qlrust.exe --settings`）。
- 拖动预览窗口位置时，鼠标指针改为手形。
- 重做图片滚轮缩放动画：480ms 平滑补间、2ms 高精度采样，并预渲染终点清晰帧，消除画面模糊与抖动；每档仍为 1.1×，只影响图片。
- 自动更新改用系统代理，不再绕过系统代理设置。
- 删除托盘中失效的「关于」项，保留「检查更新…」。
- 修复取消「窗口置顶」后，用其他应用打开仍保持置顶的问题。
- 更新时保留 `UserData` 用户配置；隐藏系统托盘后不再误报托盘失败。
- 版本号统一为 1.15.13；今晚文档中的 1.15.14 是内部试验临时号，从未对外发布。发布包附带全部 7 个 DLL 插件；旧版本产物已清理。
- 同步更新 LOG / STATUS / HANDOFF / CONVENTIONS 与 CHANGELOG。
## 1.15.11（2026-12-13）— 质量优化 + 移除放大镜 + 自动更新体验修复

用户反馈「检查更新还是下载到文件夹里，没有自动覆盖」。按本机 `UserData\logs\app.log` 实跑日志排查，
**自动覆盖其实成功了**（更新后 exe 为 1.15.11、全部文件于 22:38 被 robocopy 替换）；真正的问题是下载
全程无进度（22 MB 约 5 分钟、托盘毫无反馈），加上更新残留未清理，让人误以为"只下载没安装"。

- **下载进度**：`qlr-platform/src/net.rs` 新增 `download_to_file_with_progress`（读 Content-Length，
  按约 512 KiB / 150 ms 节流回调）；`qlr-app/src/app/update.rs` 下载时把百分比刷到托盘 tooltip，
  每 10% 记一条日志，结束后恢复默认提示。
- **残留清理**：新增 `update::cleanup_stale()`，启动时删 `updates\staging-*`、遗留 `*.zip`、`apply-update.ps1`。
- **更新器加固**：`UPDATE_SCRIPT` 改用 `%SystemRoot%\System32\robocopy.exe` 绝对路径、写
  `UserData\logs\apply-update.log`、清理 staging 失败重试 5 次。
- **文案纠正**：设置页原写"不自动下载替换"，与 1.15.8 起行为不符，改为自动下载/校验/覆盖/重启。

验证：fmt 0、clippy（`--all-targets -- -D warnings`）0、`cargo test --workspace -- --test-threads=1`
**500 passed / 0 failed / 17 ignored**（新增 `cleanup_stale_dir_removes_staging_zip_and_script_only`）、
`verify-docsync` 8/0、`verify-prod-panics` 3/0、`verify-unsafe-safety` 2/0。真机下载进度因沙箱无外网未端到端验证。

**工程质量与文档（同版本一并包含）**：本轮为工程/质量优化，不改变用户可见功能：

- **README 全面实测重写**：版本号、内置扩展名总数、包体/内存等数字全部改为脚本实测真值，并新增
  `scripts/verify-docsync.ps1` 守卫（README 与 cargo/代码真值不一致即 FAIL），杜绝再次"过时"。
- **健壮性**：盘点生产代码的 `unwrap/expect/panic`（结论：均已确认为不变式安全、畸形输入不可触发），
  新增 `scripts/verify-prod-panics.ps1` 棘轮守卫，防止后续新增可触发 panic。
- **unsafe 审计**：新增 `docs/dev/UNSAFE.md` 与 `scripts/verify-unsafe-safety.ps1`；给 9 处宿主/平台侧
  FFI 边界逐点补 `// SAFETY:` 说明，插件侧由 ABI 白名单契约统一担保。
- **测试台账**：新增 `docs/dev/TESTS-IGNORED.md`，把全部 `#[ignore]` 测试按"硬件 / 基准 / 夹具"三类
  归档并给出精确跑法。
- **文档**：新增本文件与 `docs/TROUBLESHOOTING.md`。
- **移除「放大镜」功能**：删除按住 Shift 唤出的 220×220 屏幕像素放大镜头、Shift+滚轮调倍数，以及设置页「快捷键」里对应的改键项与 `hotkeys.lens_hold` 配置；清理全部相关绘制/输入/常量/文档与截图（`docs/screenshots/preview-lens.png`）。代码零 `lens` 残留，纯位图预览不再有该叠加层。
- **版本三处同步升 1.15.11**（`Cargo.toml` / `crates/qlr-app/resources/qlrust.rc` / `README.md`）。

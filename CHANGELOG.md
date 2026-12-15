# 更新日志（CHANGELOG）

> 完整历史发布见 **GitHub Releases**（tag：`v1.8.2` … `v1.15.13`）。下方只记录仓库内的工程化变更。

## 1.15.13（2026-12-16）— 今晚汇总：七条反馈 + 图片缩放平滑动画

完整双语版见 GitHub Release 与 `dist/RELEASE_NOTES.md`。今晚的改动：

- **自动更新走系统代理**：`net.rs` 的 `get_string` / `download_to_file_with_progress` 两处 `WinHttpOpen` 由 `WINHTTP_ACCESS_TYPE_DEFAULT_PROXY` 改传 `WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY`（4），跟随系统代理/PAC。
- **删托盘「关于」**：删 `tray::menu::ABOUT` 及其菜单项、`boot.rs::on_tray` 分支；「检查更新…」保留。
- **隐藏系统托盘**：新增 `Config.hide_tray`（默认 false）+「更新与启动」区设置项，写明恢复路径（`hide_tray=false` 重启或 `qlrust.exe --settings`）；`hide_tray=true` 时启动跳过 `tray::add` 且不误报托盘失败。
- **更新保留 UserData**：`UPDATE_SCRIPT` 的 robocopy 用 `/E` 非 `/MIR`（显式 `/XF SHA256SUMS.txt`），单测断言 `/E`、无 `/MIR`、`UserData`。
- **取消置顶仍置顶（用其他应用打开后）**：`on_settings_saved` 立即把 `config.topmost||video` 应用到宿主窗；`chrome::open_external` 改按 `config.topmost||video` 判断 wanted，不再看当前 `is_topmost`。视频仍始终置顶。
- **拖动窗口手形光标**：`CursorKind::Hand`（`IDC_HAND`）+ `WM_SETCURSOR` 的 `drag_from.is_some()` 分支 + `on_drag_start` 设手形；四向/四角改大小箭头复核正常。
- **图片滚轮缩放动画**：`ZOOM_ANIM_MS=480`、`ZOOM_ANIM_TICK_MS=2`，winmm `timeSetEvent(TIME_ONESHOT)` 一帧一约，480ms ease-out cubic 补间；补间开始预渲染终点清晰帧，`on_render_done` 仅在 `zoom_anim.is_none()` 时清 `zoom_preview`，`set_zoom_to(render=true)`/重新显示清旧动画；`timeSetEvent` 失败则退回一步到位。只影响图片滚轮，其它 Kind 不变。4K PNG 单次 `--wheel 120` 实测 30–34 条 ZOOM / 481–482ms / 均 14.6–16.6ms（4ms 版 30–31 条 / 474–478ms / 15.8–16.5ms）。
- **「图片缩放动画」设置**（高级区）：默认开 = 480ms 平滑过渡，关 = 1.1× 一格一步到位、无补间；旧配置缺字段 `#[serde(default)]` 按开；改后即时生效。
- **UI 优化取舍**：仅落地上述滚轮动效；顶栏 hover、设置搜索已有不重复；深色模式/窗口淡入因成本与冷启动延迟不做（无相关代码改动）。
- **其他**：新增 `Config.hide_tray` / `Config.zoom_animation` 默认值；版本统一 1.15.13（Cargo.toml / Cargo.lock / qlrust.rc / README）；今晚文档里的「1.15.14」是内部临时号，对外统一 1.15.13。未采用并已回退：快滚轮累乘、1.61×/1.41× 上限、`zoom_wheel_limit_percent`、640ms 步长。包 7 个 DLL 插件；zip 22,027,413 B，SHA256 `BA09ABCC…DCAB5`，exe SHA256 `E6187A17…C36C`。
- 验证：`cargo fmt --all -- --check` 0、`cargo clippy --all-targets -- -D warnings` 0、`cargo test --workspace` 503 passed / 0 failed / 17 ignored、`verify-docsync` 8 PASS、`verify-layers` 14 PASS。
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

# 更新日志（CHANGELOG）

> 完整历史发布见 **GitHub Releases**（tag：`v1.8.2` … `v1.15.11`）。下方只记录仓库内的工程化变更。

## 1.15.11（2026-12-13）— 质量优化 + 移除放大镜功能

本轮为**工程/质量**优化，不改变用户可见功能：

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

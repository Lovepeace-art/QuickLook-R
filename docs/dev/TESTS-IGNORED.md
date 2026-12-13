# 被 `#[ignore]` 的测试：分类与跑法

这些测试默认不跑（`cargo test` 会显示 `ignored`），原因都是**依赖真实硬件 / 真实夹具 / 是基准测量**，
不是代码有问题。下面按类别列出，并给出精确跑法。统一：先用 `scripts\make-fixtures.ps1` 造能造的夹具
（PNG/JPEG/PDF），或准备真实文件。

## A. 依赖真实硬件 / 系统（不具可重复性，需真机手动跑）

| 位置 | 测试 | 依赖 | 跑法 |
|---|---|---|---|
| `qlr-platform/src/audio_out.rs` | `wasapi_plays_sine` | WASAPI 默认渲染端点（真出声） | `cargo test -p qlr-platform wasapi_plays_sine -- --ignored --nocapture` |
| `qlr-platform/src/audio.rs` | `playback_advances_then_pause_freezes` | 真实音频设备 | `cargo test -p qlr-platform playback_advances_then_pause_freezes -- --ignored --nocapture` |
| `qlr-platform/src/audio.rs` | `probe_mci_video_support` | 会真的打开视频设备（可能弹窗），仅手动评估 MCI 对 mp4 的支持面 | `cargo test -p qlr-platform probe_mci_video_support -- --ignored --nocapture` |
| `qlr-platform/src/clipboard.rs` | `write_then_read_back_round_trips` | 系统剪贴板 | `cargo test -p qlr-platform write_then_read_back_round_trips -- --ignored --nocapture` |
| `qlr-platform/src/thumbnail.rs` | `shell_thumbnail_48mp_timing` | 真实 Windows Shell + 48MP 夹具（`48mp_8000x6000.jpg`） | `cargo test -p qlr-platform shell_thumbnail_48mp_timing -- --ignored --nocapture` |
| `qlr-plugin-font/src/lib.rs` | `renders_real_font_nonblank` | 真实系统字体 | `cargo test -p qlr-plugin-font renders_real_font_nonblank -- --ignored --nocapture` |

## B. 基准 / 性能测量（`--release` 跑，看耗时不要看断言）

| 位置 | 测试 | 说明 | 跑法 |
|---|---|---|---|
| `qlr-app/src/app/tests.rs` | `bench_video_lock_hold` | 视频锁窗帧保持 | `cargo test --release -p qlr-app video_lock_hold -- --ignored --nocapture` |
| `qlr-render/src/html.rs` | `bench_html_phases` | HTML 各阶段耗时（需 HTML 夹具） | `cargo test --release -p qlr-render bench_html_phases -- --ignored --nocapture` |
| `qlr-render/src/markdown.rs` | `bench_md_phases` | Markdown 各阶段耗时 | `cargo test --release -p qlr-render bench_md_phases -- --ignored --nocapture` |
| `qlr-render/src/pdf.rs` | `bench_pdf_costs` | PDF 各阶段（需 PDF 夹具 + `QLRUST_PDFIUM`） | `cargo test --release -p qlr-render bench_pdf_costs -- --ignored --nocapture` |
| `qlr-render/src/image_view.rs` | `bench_jpeg_zoom_steps` | JPEG 缩放各步耗时 | `cargo test --release -p qlr-render bench_jpeg_zoom_steps -- --ignored --nocapture` |
| `qlr-render/src/scale.rs` | `bench_downscale` | 缩小算子耗时 | `cargo test --release -p qlr-render bench_downscale -- --ignored --nocapture` |
| `qlr-render/src/media.rs` | `bench_frame_stream_decode` | 需大视频：`QLRUST_BENCH_VIDEO` 指向它 | `$env:QLRUST_BENCH_VIDEO="<大视频路径>"; cargo test --release -p qlr-render bench_frame_stream_decode -- --ignored --nocapture` |

## C. 需要真实夹具（造不出就 SKIP/忽略）

| 位置 | 测试 | 依赖 | 跑法 |
|---|---|---|---|
| `qlr-render/src/sheet.rs` | `conditional_formatting_fixture` | 带条件格式的真实 xlsx（仓库不生成 xlsx 夹具） | 设 `QLRUST_FIXTURES` 指向含该文件的目录后 `cargo test -p qlr-render conditional_formatting_fixture -- --ignored --nocapture` |
| `qlr-render/src/sheet.rs` | `perf_parse_real_sample` | 真实大 xlsx 样本 | `cargo test --release -p qlr-render perf_parse_real_sample -- --ignored --nocapture` |
| `qlr-render/src/media.rs` | `audio_stream_decodes_pcm16` | `QLRUST_MEDIA_FIXTURES` 指向含 `video-demo.mp4` 的目录 + Media Foundation | `$env:QLRUST_MEDIA_FIXTURES="<目录>"; cargo test -p qlr-render audio_stream_decodes_pcm16 -- --ignored --nocapture` |
| `qlr-render/src/media.rs` | `dump_first_frame_png` | `QLRUST_BENCH_VIDEO` + `QLRUST_FRAME_OUT`（手动落盘首帧） | `$env:QLRUST_BENCH_VIDEO="<视频>"; $env:QLRUST_FRAME_OUT="<输出.png>"; cargo test -p qlr-render dump_first_frame_png -- --ignored --nocapture` |

## 相关环境变量

`QLRUST_FIXTURES`（通用夹具目录）、`QLRUST_MEDIA_FIXTURES`（媒体夹具目录）、`QLRUST_BENCH_VIDEO`（大视频）、
`QLRUST_FRAME_OUT`（首帧落盘路径）、`QLRUST_PDFIUM`（pdfium.dll 路径）、`QLRUST_MPV_DLL`（libmpv 路径）。

## 结论

这些 `#[ignore]` **都是合理的**：A/B/C 三类都无法在 CI/无头环境稳定跑，硬塞进默认 `cargo test` 只会制造
flaky。真正要防的是"新写的普通测试被误标 ignore"——评审时对照本表即可。

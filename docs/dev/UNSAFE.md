# unsafe 使用策略与审计

本仓库是 Windows 原生预览器，`unsafe` 全部集中在 **FFI 边界**（Win32 / COM / libmpv / 插件 ABI）。
目标不是"消灭 unsafe"，而是把它**约束在边界、逐点可审、不得新增可被畸形输入触发的崩溃**。

## 一、策略

1. **只在边界用 unsafe**：Win32/COM 调用、C ABI 结构体读写、裸指针 ↔ 切片的转换、函数指针 transmute。
   纯 Rust 逻辑里不出现 unsafe。
2. **每个不安全操作必须有一句 `// SAFETY:`**，说清"为什么这里的指针/长度/生命周期/签名是成立的"。
   `scripts/verify-unsafe-safety.ps1` 会把这条钉死（非插件 crate 一旦有裸 `transmute`/`from_raw_parts`/
   `mem::zeroed` 等而没有紧邻的 SAFETY，就 FAIL）。
3. **插件侧统一由 ABI 契约担保**：`crates/qlr-plugin-*` 内的 `from_raw_parts(path, path_len)`、
   `slice_from_raw_parts_mut(pixels, len)`、`Vec::from_raw_parts(ptr, len, len)` 都属于插件 ABI
   （见 `crates/qlr-plugin-api/src/lib.rs` 顶部契约），由该契约保证，不再逐处重复注释；守卫脚本对
   `qlr-plugin-*` 走白名单，但**新增插件仍需遵守同一契约**。
4. **信任边界**：来自外部的数据（文件路径、插件返回值、WM_COPYDATA、注册表）一律先校验
   （null / 长度上限 / magic）再转成切片；已有 `MAX_PIXELS`、`MAX_PAYLOAD`、`MAX_TEXT_OUTPUT_BYTES` 等上限。

## 二、宿主/平台侧逐点审计（均已在源码内联 `// SAFETY:`）

| 位置 | 构造 | 为什么安全 |
|---|---|---|
| `qlr-platform/src/win11.rs:76` | `transmute(proc)` → `RtlGetVersion` | `proc=GetProcAddress("RtlGetVersion")` 已判非 null；该导出签名恰为 `extern "system" fn(*mut OsVersionInfoW)->i32` |
| `qlr-platform/src/mpv.rs:54` | `transmute_copy(&p)` | `p` 为 GetProcAddress 非 null 符号地址；`T` 恒为函数指针（与指针同大小）；调用方 `need()` 已核对签名 |
| `qlr-platform/src/instance.rs:92` | `from_raw_parts(lpData, cbData)` | `lparam` 是 WM_COPYDATA 的 COPYDATASTRUCT，系统在消息期保证有效；已校验 magic/非 null/`cbData ≤ MAX_PAYLOAD` |
| `qlr-platform/src/autostart.rs:57` | `from_raw_parts(wide.as_ptr() as *const u8, len*2)` | `wide` 为作用域内 `Vec<u16>`；按字节视图只在紧随的 `RegSetValueExW` 调用期使用 |
| `qlr-platform/src/tray.rs:199` | `mem::zeroed::<NOTIFYICONDATAW>()` | `#[repr(C)]` 结构，成员皆为整数/指针/内联数组，全零合法；随后逐字段赋值 |
| `qlr-platform/src/audio_out.rs:403,411` | `from_raw_parts_mut(dst as *mut f32/i32, samples)` | `dst` 由调用方按协商格式分配，容量为 `samples` 个样本；`samples=src.len()/2` 与 s16le 帧数一致 |
| `qlr-core/src/plugins.rs:120` | `from_raw_parts(ptr, len)`（plugin text） | 依 ABI，`qlr_plugin_text` 成功后 `(ptr,len)` 是合法 UTF-8 缓冲；已校验非 null、`0<len≤MAX_TEXT_OUTPUT_BYTES`，立即 `to_vec` |
| `qlr-core/src/plugins.rs:426` | `from_raw_parts(ptr, len)`（plugin info 字符串） | 依 ABI 为合法 UTF-8 字节对；已校验非 null、`len≤4096`，立即 `to_vec` |

## 三、插件侧（由 ABI 担保，代表性位置）

`crates/qlr-plugin-{office,font,image,tar,textfmt,demo}/src/lib.rs` 中的：
- `from_raw_parts(path, path_len)`：`path/path_len` 是宿主传入的、仅在调用期有效的 UTF-8 路径字节对，调用前已判 `path` 非 null、`path_len>0`。
- `slice_from_raw_parts_mut(image.pixels, image.len)`：`image` 是插件自己刚分配、准备交还宿主的位图缓冲（`pixels` 指向 `len` 字节 RGBA8）。
- `Vec::from_raw_parts(ptr, len, len)`：释放的是插件自己经 `qlr_plugin_free` 收到、由插件分配的同参数内存，capacity==len 成立。

## 四、回归

- `scripts/verify-unsafe-safety.ps1`：纯静态，检查非插件 crate 的裸危险构造是否都有紧邻 `// SAFETY:`。
- `cargo test --workspace`、`cargo clippy --workspace -- -D warnings` 仍需全绿。

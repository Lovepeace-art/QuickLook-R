//! 自动更新检查与「下载→覆盖安装」的编排。
//!
//! 分工：版本/清单逻辑在 `qlr_core::update`（可单测），网络在 `qlr_platform::net`，
//! 覆盖安装由本模块解压到 staging 后拉起一个外部 PowerShell 更新器完成（Windows 上
//! 运行中的 exe/插件 DLL 无法被原地覆盖，必须等本进程退出后再换）。
//!
//! 设计原则：
//! - **后台检查只提醒、不打扰**：启动时的静默检查发现新版本仅弹托盘气泡，不下载、不重启。
//! - **用户显式点「检查更新」才下载**，校验 SHA256 后自动解压并覆盖、重启（1.15.8 起，
//!   取代了旧版"下载到 updates 目录、让用户自己解压覆盖"的半自动做法）。
//! - 覆盖失败（目录只读、解压异常等）时回退为"下载到 updates 目录 + 打开文件夹手动解压"。

use super::*;

use qlr_core::update as upd;

use std::os::windows::process::CommandExt;
use std::process::Command;

/// 每天最多自动查一次（用户手动点不受此限）。
const AUTO_INTERVAL_HOURS: u64 = 24;
/// 拉取清单的超时。
const FETCH_TIMEOUT_MS: u32 = 8000;

/// 进程内缓存「已发现的可用版本」，供 UI / 托盘菜单二次点开下载页。
static AVAILABLE: Mutex<Option<upd::UpdateManifest>> = Mutex::new(None);

/// 已有可用新版本吗？（供将来的顶栏/设置页读取）
pub(crate) fn available() -> Option<upd::UpdateManifest> {
    AVAILABLE.lock().ok().and_then(|g| g.clone())
}

/// 启动时调用：开启且到期才在后台静默查一次。
pub(crate) fn startup_check(host: HWND, config: Config) {
    if !config.update_check {
        return;
    }
    if !upd::should_check(
        config.last_update_check,
        upd::now_unix(),
        AUTO_INTERVAL_HOURS,
    ) {
        log_debug!(
            SCOPE,
            "自动更新：距上次检查不足 {AUTO_INTERVAL_HOURS} 小时，跳过"
        );
        return;
    }
    spawn_check(host, config, false);
}

/// 托盘「检查更新」调用：无论是否到期都查一次，并给用户反馈。
pub(crate) fn manual_check(host: HWND, config: Config) {
    spawn_check(host, config, true);
}

/// 托盘「检查更新」的完整语义：若已发现带直链的可用版本，就在后台下载；
/// 否则现场重新检查一次（检查里会按需下载或打开下载页）。
pub(crate) fn check_or_open(host: HWND, config: Config) {
    if let Some(m) = available()
        && let Some(durl) = m.download_url.clone()
    {
        let host_raw = host.0 as isize;
        std::thread::spawn(move || {
            let host = HWND(host_raw as *mut core::ffi::c_void);
            download_and_verify(host, &m, &durl);
        });
        return;
    }
    manual_check(host, config);
}

/// 下载更新包 →（若有 SHA256）校验 → 提示路径。失败则回退打开下载页。
fn download_and_verify(host: HWND, m: &upd::UpdateManifest, durl: &str) {
    let name = durl
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("qlrust-{}.zip", m.version.trim_start_matches('v')));
    let dir = qlr_core::paths::data_dir().join("updates");
    let _ = std::fs::create_dir_all(&dir);
    let dest = dir.join(&name);
    let base_tip = format!("{}（右键菜单）", version::banner());
    tray::notify(
        host,
        TRAY_ID,
        "开始下载更新",
        &format!("v{} 正在下载，可在托盘查看进度…", m.version),
    );
    // 进度 → 托盘提示：只在整数百分比变化时刷一次，避免频繁 NIM_MODIFY。
    let mut last_pct: i32 = -1;
    let mut on_progress = |done: u64, total: u64| {
        let pct: i32 = done
            .saturating_mul(100)
            .checked_div(total)
            .map(|v| v as i32)
            .unwrap_or(-1);
        if pct == last_pct {
            return;
        }
        last_pct = pct;
        let tip = if pct >= 0 {
            format!("QLRust 更新 v{}：{pct}%", m.version)
        } else {
            format!(
                "QLRust 更新 v{}：{:.1} MB",
                m.version,
                done as f64 / 1_048_576.0
            )
        };
        tray::set_tooltip(host, TRAY_ID, &tip);
        if pct >= 0 && pct % 10 == 0 {
            log_info!(SCOPE, "更新下载进度 {pct}%（{done}/{total} 字节）");
        }
    };
    let result = qlr_platform::net::download_to_file_with_progress(
        durl,
        &dest,
        120_000,
        512 * 1024 * 1024,
        &mut on_progress,
    );
    tray::set_tooltip(host, TRAY_ID, &base_tip); // 恢复默认提示
    match result {
        Ok(bytes) => {
            let verified = match (&m.sha256, std::fs::read(&dest)) {
                (Some(want), Ok(data)) => upd::sha256_hex(&data).eq_ignore_ascii_case(want),
                (None, _) => true,
                (Some(_), Err(_)) => false,
            };
            if verified {
                log_info!(SCOPE, "更新已下载：{}（{} 字节）", dest.display(), bytes);
                match apply_update(&dir, &dest, &m.version) {
                    Ok(()) => {
                        // staging 已就绪、更新器已拉起：投递消息让 UI 线程优雅退出，
                        // 更新器在本进程结束后覆盖 exe/plugins 并重启新版。
                        log_info!(SCOPE, "更新已解压并就绪，准备退出并重启以完成覆盖");
                        tray::notify(
                            host,
                            TRAY_ID,
                            "正在更新",
                            &format!("v{} 即将重启并完成安装…", m.version),
                        );
                        window::post(host, ipc::WM_QLR_APPLY_UPDATE);
                    }
                    Err(e) => {
                        // 覆盖失败（如目录只读 / 解压异常）：退回旧行为，交用户手动解压覆盖。
                        log_warn!(SCOPE, "自动覆盖更新失败：{e}；回退为手动解压");
                        let _ = qlr_platform::net::open_url(&dir.to_string_lossy());
                        tray::notify(
                            host,
                            TRAY_ID,
                            "更新已下载（需手动）",
                            &format!("v{} 已下载到 updates 目录，请退出后解压覆盖", m.version),
                        );
                    }
                }
            } else {
                let _ = std::fs::remove_file(&dest);
                log_warn!(SCOPE, "更新包 SHA256 校验失败，已删除");
                if !m.url.is_empty() {
                    let _ = qlr_platform::net::open_url(&m.url);
                }
                tray::notify(
                    host,
                    TRAY_ID,
                    "更新校验失败",
                    "下载的更新包校验不通过，已打开下载页",
                );
            }
        }
        Err(e) => {
            log_warn!(SCOPE, "下载更新失败：{e}");
            if !m.url.is_empty() {
                let _ = qlr_platform::net::open_url(&m.url);
            }
            tray::notify(host, TRAY_ID, "下载失败", "已为你打开下载页，可手动下载");
        }
    }
}

fn spawn_check(host: HWND, config: Config, interactive: bool) {
    // HWND 不是 Send：只搬裸值进线程，在线程里重建（tray 也需要它来弹气泡）。
    let host_raw = host.0 as isize;
    std::thread::spawn(move || {
        let host = HWND(host_raw as *mut core::ffi::c_void);

        // 优先级：环境变量 > 配置 > 内置默认源（发布仓 releases/latest）。
        let url = std::env::var(upd::ENV_UPDATE_URL)
            .ok()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                let s = config.update_manifest_url.trim().to_string();
                if s.is_empty() { None } else { Some(s) }
            })
            .unwrap_or_else(|| upd::DEFAULT_UPDATE_URL.to_string());
        let url = url.trim().to_string();

        match qlr_platform::net::get_string(&url, FETCH_TIMEOUT_MS) {
            Ok(text) => match upd::UpdateManifest::parse(&text) {
                Ok(m) => {
                    mark_checked();
                    let newer = upd::is_newer(version::VERSION, &m.version);
                    let skipped = config.skipped_version.as_deref() == Some(m.version.as_str());
                    if newer && !skipped {
                        if let Ok(mut g) = AVAILABLE.lock() {
                            *g = Some(m.clone());
                        }
                        log_info!(
                            SCOPE,
                            "自动更新：发现新版本 {}（当前 {}），直链 {} / 页面 {}",
                            m.version,
                            version::VERSION,
                            m.download_url.as_deref().unwrap_or("（无）"),
                            if m.url.is_empty() {
                                "（无）"
                            } else {
                                &m.url
                            }
                        );
                        if interactive && let Some(durl) = m.download_url.clone() {
                            download_and_verify(host, &m, &durl);
                        } else if interactive && !m.url.is_empty() {
                            // 清单没有直链资产（如自托管只给了页面）：打开下载页。
                            let _ = qlr_platform::net::open_url(&m.url);
                            tray::notify(
                                host,
                                TRAY_ID,
                                "检查更新",
                                &format!("v{} 可用，已打开下载页", m.version),
                            );
                        } else {
                            tray::notify(
                                host,
                                TRAY_ID,
                                "QLRust 有新版本",
                                &format!("v{} 可用，右键托盘 → 检查更新", m.version),
                            );
                        }
                    } else if interactive {
                        let msg = if newer && skipped {
                            format!("v{} 已被你跳过", m.version)
                        } else {
                            format!("已是最新版本 v{}", version::VERSION)
                        };
                        log_info!(SCOPE, "手动检查更新：{msg}");
                        tray::notify(host, TRAY_ID, "检查更新", &msg);
                    }
                }
                Err(e) => {
                    log_warn!(SCOPE, "更新清单解析失败：{e}");
                    if interactive {
                        tray::notify(host, TRAY_ID, "检查更新", &format!("清单格式不对：{e}"));
                    }
                }
            },
            Err(e) => {
                log_warn!(SCOPE, "拉取更新清单失败：{e}");
                if interactive {
                    tray::notify(host, TRAY_ID, "检查更新", &format!("联网检查失败：{e}"));
                }
            }
        }
    });
}

/// 记录本次检查时间（后台线程直接读写磁盘上的配置，避免碰会话状态）。
fn mark_checked() {
    let path = paths::config_path();
    let (mut config, _err) = Config::load(&path);
    config.last_update_check = Some(upd::now_unix());
    if let Err(e) = config.save(&path) {
        log_warn!(SCOPE, "记录更新检查时间失败：{e}");
    }
}

/// 启动时清理上次更新残留：`updates\staging-*`、遗留 zip、`apply-update.ps1`。
///
/// 更新器本应在覆盖完成后自删 staging，但若被提前结束（进程树被杀）或权限异常就会残留，
/// 让 `updates` 目录看起来"只下载没安装"。这里在每次启动时兜底清理一次。
pub(crate) fn cleanup_stale() {
    let dir = qlr_core::paths::data_dir().join("updates");
    let n = cleanup_stale_dir(&dir);
    if n > 0 {
        log_info!(SCOPE, "已清理上次更新残留 {n} 项（updates 目录）");
    }
}

/// 清理一个 updates 目录：删 `staging-*` 目录、`*.zip`、`apply-update.ps1`；其它文件不动。
/// 返回删除成功的条目数。
fn cleanup_stale_dir(dir: &Path) -> u32 {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0u32;
    for ent in rd.flatten() {
        let p = ent.path();
        let name = ent.file_name();
        let name = name.to_string_lossy();
        let is_staging = name.starts_with("staging-");
        let is_zip = name.ends_with(".zip");
        let is_script = name == "apply-update.ps1";
        if !(is_staging || is_zip || is_script) {
            continue;
        }
        let ok = if p.is_dir() {
            std::fs::remove_dir_all(&p).is_ok()
        } else {
            std::fs::remove_file(&p).is_ok()
        };
        if ok {
            removed += 1;
        }
    }
    removed
}

/// 覆盖安装分两步：先解压到 `updates\staging-<版本>`，再拉起外部更新器。
///
/// 之所以要外部进程：Windows 上正在运行的 `qlrust.exe` 与已加载的插件 DLL 无法被
/// 原地覆盖，只能等本进程退出后由另一个进程去换文件。
fn apply_update(dir: &Path, zip: &Path, version: &str) -> std::io::Result<()> {
    let staging = dir.join(format!("staging-{version}"));
    if staging.exists() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    std::fs::create_dir_all(&staging)?;
    extract_zip(zip, &staging)?;
    spawn_updater(dir, &staging)?;
    // 包已解压，删掉 zip 省空间（真正要覆盖的内容在 staging 里）。
    let _ = std::fs::remove_file(zip);
    Ok(())
}

/// 解压发布包到 `dest`。用 `enclosed_name()` 拒绝 `../` 越界（zip-slip 防护）。
fn extract_zip(zip_path: &Path, dest: &Path) -> std::io::Result<()> {
    let file = std::fs::File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let Some(rel) = entry.enclosed_name() else {
            continue;
        };
        let out = dest.join(rel);
        if entry.is_dir() {
            std::fs::create_dir_all(&out)?;
        } else {
            if let Some(parent) = out.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut f = std::fs::File::create(&out)?;
            std::io::copy(&mut entry, &mut f)?;
        }
    }
    Ok(())
}

/// 把更新器脚本写到 `updates\apply-update.ps1` 并以 `CREATE_NO_WINDOW` 拉起。
/// 脚本参数：主进程 PID、staging、目标 exe 目录、新版 exe 路径。
fn spawn_updater(dir: &Path, staging: &Path) -> std::io::Result<()> {
    let exe = std::env::current_exe()?;
    let target = paths::exe_dir();
    let script = dir.join("apply-update.ps1");
    std::fs::write(&script, UPDATE_SCRIPT.as_bytes())?;
    let mut cmd = Command::new("powershell.exe");
    cmd.arg("-NoProfile")
        .arg("-NonInteractive")
        .arg("-WindowStyle")
        .arg("Hidden")
        .arg("-ExecutionPolicy")
        .arg("Bypass")
        .arg("-File")
        .arg(&script)
        .arg("-WaitPid")
        .arg(std::process::id().to_string())
        .arg("-Staging")
        .arg(staging)
        .arg("-Target")
        .arg(&target)
        .arg("-Exe")
        .arg(&exe);
    // CREATE_NO_WINDOW（0x0800_0000）：避免闪一下黑框。
    cmd.creation_flags(0x0800_0000);
    cmd.spawn()?;
    Ok(())
}

/// 覆盖安装脚本：等主进程退出 → robocopy 覆盖（保留 UserData）→ 启动新版 → 清 staging。
///
/// 用 `robocopy /E`（复制、不镜像）而非 `/MIR`：这样不会删除 `UserData\`（配置/日志）。
/// robocopy 退出码 < 8 视为成功（0=无变化、1=已复制、2/3=有额外文件/目录）。
const UPDATE_SCRIPT: &str = r#"param(
    [Parameter(Mandatory=$true)][int]$WaitPid,
    [Parameter(Mandatory=$true)][string]$Staging,
    [Parameter(Mandatory=$true)][string]$Target,
    [Parameter(Mandatory=$true)][string]$Exe
)
$ErrorActionPreference = 'SilentlyContinue'
$log = Join-Path $Target 'UserData\logs\apply-update.log'
function Log($m) { try { Add-Content -LiteralPath $log -Value ("{0} {1}" -f (Get-Date -Format 'o'), $m) } catch {} }
Log "更新器启动 pid=$WaitPid staging=$Staging target=$Target"
$rc = Join-Path $env:SystemRoot 'System32\robocopy.exe'
# 等主进程退出（最多约 20 秒）
for ($i = 0; $i -lt 100; $i++) {
    if (-not (Get-Process -Id $WaitPid -ErrorAction SilentlyContinue)) { break }
    Start-Sleep -Milliseconds 200
}
Start-Sleep -Milliseconds 500
# 覆盖安装：/E 只复制不镜像，不删 UserData；退出码 <8 视为成功
$copied = $false
for ($try = 0; $try -lt 30; $try++) {
    & $rc $Staging $Target /E /R:1 /W:1 /XF SHA256SUMS.txt /COPY:DAT /NFL /NDL /NJH /NJS /NP | Out-Null
    $code = $LASTEXITCODE
    Log ("robocopy try={0} exit={1}" -f $try, $code)
    if ($code -lt 8) { $copied = $true; break }
    Start-Sleep -Milliseconds 400
}
if (-not $copied) { Log 'robocopy 全部失败，放弃覆盖（保留旧版）' }
# 启动新版
Start-Process -FilePath $Exe -WorkingDirectory $Target
Log "已启动新版 $Exe"
Start-Sleep -Milliseconds 800
# 清理 staging（失败就留给下次启动的 cleanup_stale 兜底）
for ($i = 0; $i -lt 5; $i++) {
    Remove-Item -LiteralPath $Staging -Recurse -Force
    if (-not (Test-Path -LiteralPath $Staging)) { break }
    Start-Sleep -Milliseconds 300
}
Log ("staging 是否已清理=" + (-not (Test-Path -LiteralPath $Staging)))
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn extract_zip_writes_nested_files() {
        let dir = std::env::temp_dir().join(format!("qlr-upd-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let zip_path = dir.join("a.zip");
        {
            let f = std::fs::File::create(&zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            zw.start_file("hello.txt", opts).unwrap();
            zw.write_all(b"hi").unwrap();
            zw.start_file("plugins/x.dll", opts).unwrap();
            zw.write_all(b"dll").unwrap();
            zw.finish().unwrap();
        }
        let out = dir.join("out");
        extract_zip(&zip_path, &out).unwrap();
        assert_eq!(
            std::fs::read_to_string(out.join("hello.txt")).unwrap(),
            "hi"
        );
        assert_eq!(std::fs::read(out.join("plugins/x.dll")).unwrap(), b"dll");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn updater_script_is_written() {
        let dir = std::env::temp_dir().join(format!("qlr-upd-script-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("apply-update.ps1");
        std::fs::write(&p, UPDATE_SCRIPT.as_bytes()).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.contains("robocopy"));
        // 1.15.13 复核：覆盖安装必须用 /E 而不是 /MIR，否则会删掉 UserData 里的配置/日志。
        assert!(text.contains("/E "));
        assert!(!text.contains("/MIR"));
        assert!(text.contains("UserData"));
        assert!(text.contains("WaitPid"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cleanup_stale_dir_removes_staging_zip_and_script_only() {
        let root = std::env::temp_dir().join(format!("qlr-upd-clean-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("staging-v9.9.9")).unwrap();
        std::fs::write(root.join("staging-v9.9.9").join("qlrust.exe"), b"x").unwrap();
        std::fs::write(root.join("qlrust-9.9.9-win64.zip"), b"z").unwrap();
        std::fs::write(root.join("apply-update.ps1"), b"s").unwrap();
        std::fs::write(root.join("keep-me.txt"), b"k").unwrap();

        let removed = cleanup_stale_dir(&root);
        assert_eq!(removed, 3, "应删掉 staging 目录 + zip + ps1 共 3 项");
        assert!(!root.join("staging-v9.9.9").exists());
        assert!(!root.join("qlrust-9.9.9-win64.zip").exists());
        assert!(!root.join("apply-update.ps1").exists());
        assert!(root.join("keep-me.txt").exists(), "无关文件必须保留");
        let _ = std::fs::remove_dir_all(&root);
    }
}

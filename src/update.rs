//! Checking GitHub for a newer Glovebox, downloading this system's build and putting it in place.
//!
//! One request at startup: `GET /repos/{REPO}/releases/latest`. A 404 (no releases, or the repo
//! is private) just means "nothing to do". `GLOVEBOX_UPDATE_API` points it at a test server.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

pub const REPO: &str = "bj0urne/glovebox";

#[derive(Clone, Debug, Default)]
pub struct Release {
    pub tag: String,
    pub version: String,
    pub notes: String,
    pub page: String,
    /// (file name, download URL)
    pub assets: Vec<(String, String)>,
}

/// How this copy of Glovebox was installed, which decides the file to fetch and how to swap it in.
#[derive(Clone, Debug)]
pub enum Kind {
    /// Linux .deb in /usr: needs root, so it goes through pkexec + apt.
    Deb,
    /// Linux tarball (install.sh puts it in ~/.local/bin) or any other loose binary.
    LinuxExe(PathBuf),
    WindowsExe(PathBuf),
    /// The Glovebox.app bundle.
    MacApp(PathBuf),
}

fn api_base() -> String {
    std::env::var("GLOVEBOX_UPDATE_API").unwrap_or_else(|_| "https://api.github.com".into())
}

fn client(timeout: u64) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(timeout))
        .user_agent(concat!("Glovebox/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| e.to_string())
}

pub fn parse_version(s: &str) -> Option<(u32, u32, u32)> {
    let s = s.trim().trim_start_matches(['v', 'V']);
    let core = s.split(['-', '+']).next()?;
    let mut it = core.split('.').map(|p| p.parse::<u32>().ok());
    Some((it.next()??, it.next().flatten().unwrap_or(0), it.next().flatten().unwrap_or(0)))
}

pub fn current() -> (u32, u32, u32) {
    parse_version(env!("CARGO_PKG_VERSION")).unwrap_or((0, 0, 0))
}

/// The newest release, if it's newer than this build.
pub async fn latest() -> Result<Option<Release>, String> {
    let url = format!("{}/repos/{}/releases/latest", api_base(), REPO);
    let r = client(15)?
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if r.status().as_u16() == 404 {
        return Ok(None);
    }
    if !r.status().is_success() {
        return Err(format!("GitHub answered {}", r.status()));
    }
    let v: Value = r.json().await.map_err(|e| e.to_string())?;
    if v["draft"].as_bool() == Some(true) || v["prerelease"].as_bool() == Some(true) {
        return Ok(None);
    }
    let tag = v["tag_name"].as_str().unwrap_or("").to_string();
    let Some(ver) = parse_version(&tag) else { return Ok(None) };
    if ver <= current() {
        return Ok(None);
    }
    let assets = v["assets"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| Some((x["name"].as_str()?.to_string(), x["browser_download_url"].as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default();
    Ok(Some(Release {
        version: format!("{}.{}.{}", ver.0, ver.1, ver.2),
        tag,
        notes: clean_notes(v["body"].as_str().unwrap_or("")),
        page: v["html_url"].as_str().unwrap_or("").to_string(),
        assets,
    }))
}

/// GitHub's release notes are Markdown; show them as plain text.
fn clean_notes(md: &str) -> String {
    let mut out = Vec::new();
    for line in md.lines() {
        let l = line.trim_end();
        let l = l.trim_start_matches('#').trim_start();
        let l = if let Some(rest) = l.strip_prefix("* ").or_else(|| l.strip_prefix("- ")) {
            format!("•  {rest}")
        } else {
            l.to_string()
        };
        out.push(l.replace("**", "").replace('`', ""));
    }
    let s = out.join("\n").trim().to_string();
    if s.is_empty() { "No notes for this release.".into() } else { s }
}

pub fn kind() -> Option<Kind> {
    let exe = std::env::current_exe().ok()?;
    let exe = exe.canonicalize().unwrap_or(exe);
    if cfg!(target_os = "macos") {
        let app = exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app"))?;
        return Some(Kind::MacApp(app.to_path_buf()));
    }
    if cfg!(windows) {
        return Some(Kind::WindowsExe(exe));
    }
    if exe.starts_with("/usr/") {
        return Some(Kind::Deb);
    }
    Some(Kind::LinuxExe(exe))
}

/// The release file for this system and install kind.
pub fn asset_for<'a>(rel: &'a Release, kind: &Kind) -> Option<&'a str> {
    let arch = std::env::consts::ARCH; // x86_64, aarch64
    let pick = |want: &dyn Fn(&str) -> bool| rel.assets.iter().find(|(n, _)| want(n)).map(|(_, u)| u.as_str());
    match kind {
        Kind::Deb => {
            let deb_arch = if arch == "aarch64" { "arm64" } else { "amd64" };
            pick(&|n| n.ends_with(&format!("_{deb_arch}.deb")))
        }
        Kind::LinuxExe(_) => pick(&|n| n.starts_with("glovebox-linux") && n.contains(arch) && n.ends_with(".tar.gz")),
        Kind::WindowsExe(_) => pick(&|n| n.to_lowercase().ends_with(".exe")),
        Kind::MacApp(_) => pick(&|n| n.starts_with("Glovebox-macos") && n.ends_with(".zip")),
    }
}

fn work_dir() -> Result<PathBuf, String> {
    let d = std::env::temp_dir().join(format!("glovebox-update-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    Ok(d)
}

fn run(cmd: &mut Command) -> Result<(), String> {
    let out = cmd.output().map_err(|e| format!("couldn't run {:?}: {e}", cmd.get_program()))?;
    if out.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        Err(format!("{:?} failed: {}", cmd.get_program(), err.trim()))
    }
}

/// Downloads `url` and installs it over this copy. Blocking parts run on a blocking thread.
pub async fn install(url: String, kind: Kind) -> Result<(), String> {
    let bytes = client(600)?
        .get(&url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?
        .bytes()
        .await
        .map_err(|e| e.to_string())?;
    let name = url.rsplit('/').next().unwrap_or("download").to_string();
    tokio::task::spawn_blocking(move || {
        let dir = work_dir()?;
        let file = dir.join(&name);
        std::fs::write(&file, &bytes).map_err(|e| e.to_string())?;
        match &kind {
            Kind::Deb => run(Command::new("pkexec").arg("apt-get").arg("install").arg("-y").arg(&file)),
            Kind::LinuxExe(exe) => {
                run(Command::new("tar").arg("-xzf").arg(&file).arg("-C").arg(&dir))?;
                let new = find_file(&dir, "glovebox").ok_or("the download has no glovebox program in it")?;
                replace_unix_exe(&new, exe)
            }
            Kind::WindowsExe(exe) => {
                // a running .exe can't be overwritten, but it can be renamed out of the way
                let old = exe.with_extension("old.exe");
                let _ = std::fs::remove_file(&old);
                std::fs::rename(exe, &old).map_err(|e| e.to_string())?;
                if let Err(e) = std::fs::copy(&file, exe) {
                    let _ = std::fs::rename(&old, exe);
                    return Err(e.to_string());
                }
                Ok(())
            }
            Kind::MacApp(app) => {
                run(Command::new("ditto").arg("-x").arg("-k").arg(&file).arg(&dir))?;
                let new = std::fs::read_dir(&dir)
                    .map_err(|e| e.to_string())?
                    .filter_map(|e| e.ok().map(|e| e.path()))
                    .find(|p| p.extension().is_some_and(|e| e == "app"))
                    .ok_or("the download has no app in it")?;
                let old = app.with_file_name(".Glovebox-old.app");
                let _ = std::fs::remove_dir_all(&old);
                std::fs::rename(app, &old).map_err(|e| e.to_string())?;
                if let Err(e) = run(Command::new("ditto").arg(&new).arg(app)) {
                    let _ = std::fs::remove_dir_all(app);
                    let _ = std::fs::rename(&old, app);
                    return Err(e);
                }
                let _ = std::fs::remove_dir_all(&old);
                Ok(())
            }
        }?;
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

fn find_file(dir: &Path, name: &str) -> Option<PathBuf> {
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        if p.is_dir() {
            if let Some(f) = find_file(&p, name) {
                return Some(f);
            }
        } else if p.file_name().is_some_and(|n| n == name) {
            return Some(p);
        }
    }
    None
}

/// Copies next to the target, then renames over it (a running binary can be replaced that way).
#[allow(unused_variables)]
fn replace_unix_exe(new: &Path, exe: &Path) -> Result<(), String> {
    let tmp = exe.with_extension("new");
    std::fs::copy(new, &tmp).map_err(|e| format!("can't write next to {}: {e}", exe.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755));
    }
    std::fs::rename(&tmp, exe).map_err(|e| e.to_string())
}

/// Starts the freshly installed copy (called after this one has shut down).
pub fn relaunch(kind: &Kind) {
    let _ = match kind {
        Kind::MacApp(app) => Command::new("open").arg("-n").arg(app).spawn(),
        Kind::Deb => Command::new("/usr/bin/glovebox").spawn(),
        Kind::LinuxExe(exe) | Kind::WindowsExe(exe) => Command::new(exe).spawn(),
    };
}

/// Leftovers of the last update (Windows keeps the old .exe until the next start).
pub fn clean_up() {
    if let Ok(exe) = std::env::current_exe() {
        if cfg!(windows) {
            let _ = std::fs::remove_file(exe.with_extension("old.exe"));
        }
        if let Some(app) = exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")) {
            let _ = std::fs::remove_dir_all(app.with_file_name(".Glovebox-old.app"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(parse_version("v0.6.10"), Some((0, 6, 10)));
        assert_eq!(parse_version("1.2"), Some((1, 2, 0)));
        assert_eq!(parse_version("v2.0.0-beta.1"), Some((2, 0, 0)));
        assert!(parse_version("v0.6.10") > parse_version("v0.6.9"));
        assert_eq!(parse_version("latest"), None);
    }

    #[test]
    fn picks_the_right_file() {
        let rel = Release {
            assets: vec![
                ("Glovebox-macos-arm64.zip".into(), "m".into()),
                ("Glovebox-windows-x86_64.exe".into(), "w".into()),
                ("glovebox-linux-x86_64.tar.gz".into(), "t".into()),
                ("glovebox_0.7.0-1_amd64.deb".into(), "d".into()),
            ],
            ..Default::default()
        };
        assert_eq!(asset_for(&rel, &Kind::MacApp("/A/Glovebox.app".into())), Some("m"));
        assert_eq!(asset_for(&rel, &Kind::WindowsExe("g.exe".into())), Some("w"));
        if std::env::consts::ARCH == "x86_64" {
            assert_eq!(asset_for(&rel, &Kind::LinuxExe("g".into())), Some("t"));
            assert_eq!(asset_for(&rel, &Kind::Deb), Some("d"));
        }
    }
}

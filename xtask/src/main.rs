//! Development tasks, run as `cargo xtask <task>` (the alias is in `.cargo/config.toml`).
//!
//! `install` builds walle in release mode and copies the executable to `~/.local/bin`.
//! On Linux it also adds walle to the app launcher: the `.desktop` file and the icon.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const USAGE: &str = "\
Usage: cargo xtask <task>

Tasks:
  install [--dir <folder>]   Build walle in release mode and copy it to ~/.local/bin,
                             or to <folder>. On Linux, also add it to the app launcher
                             (walle.desktop and the icon, in ~/.local/share)
";

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let result = match args.next().as_deref() {
        Some("install") => install_dir(args).and_then(|dir| install(&dir)),
        Some("help" | "-h" | "--help") | None => {
            print!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Some(other) => Err(format!("unknown task `{other}`\n\n{USAGE}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

/// The folder to install to: `--dir <folder>` if given, else `~/.local/bin`.
fn install_dir(mut args: impl Iterator<Item = String>) -> Result<PathBuf, String> {
    let mut dir = None;
    while let Some(arg) = args.next() {
        if arg == "--dir" {
            dir = Some(PathBuf::from(args.next().ok_or("--dir needs a folder")?));
        } else if let Some(value) = arg.strip_prefix("--dir=") {
            dir = Some(PathBuf::from(value));
        } else {
            return Err(format!("unknown argument `{arg}`\n\n{USAGE}"));
        }
    }
    match dir {
        Some(dir) => Ok(dir),
        None => Ok(home()?.join(".local").join("bin")),
    }
}

fn home() -> Result<PathBuf, String> {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    match std::env::var_os(var) {
        Some(home) if !home.is_empty() => Ok(PathBuf::from(home)),
        _ => Err(format!("{var} is not set, so there is no home folder to install to; pass --dir <folder>")),
    }
}

/// The repository: this crate's folder is `xtask` in it.
fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask is in the repository")
}

/// Where cargo puts what it builds. A `target-dir` in a cargo config file is not looked up.
fn target_dir() -> PathBuf {
    ["CARGO_TARGET_DIR", "CARGO_BUILD_TARGET_DIR"]
        .iter()
        .find_map(|var| std::env::var_os(var).filter(|dir| !dir.is_empty()))
        // Cargo reads a relative folder against where it is run, which is the repository here.
        .map_or_else(|| root().join("target"), |dir| root().join(dir))
}

fn install(dir: &Path) -> Result<(), String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let status = Command::new(cargo)
        .args(["build", "--release", "--locked", "--package", "walle"])
        .current_dir(root())
        .status()
        .map_err(|e| format!("could not run cargo: {e}"))?;
    if !status.success() {
        return Err("the build failed; nothing was installed".into());
    }

    let name = format!("walle{}", std::env::consts::EXE_SUFFIX);
    let built = target_dir().join("release").join(&name);
    if !built.is_file() {
        return Err(format!("the build did not leave {}", built.display()));
    }

    std::fs::create_dir_all(dir).map_err(|e| format!("creating {}: {e}", dir.display()))?;
    let target = dir.join(&name);
    // Copied beside and renamed: never half an executable where the old one was.
    let new = dir.join(format!("{name}.new"));
    std::fs::copy(&built, &new).map_err(|e| format!("copying to {}: {e}", new.display()))?;
    if let Err(e) = replace(&new, &target) {
        let _ = std::fs::remove_file(&new);
        return Err(format!("replacing {}: {e}", target.display()));
    }
    println!("Installed {}", target.display());

    if cfg!(all(unix, not(target_os = "macos"))) {
        install_launcher(&target, &data_home()?)?;
    }
    if !on_path(dir) {
        println!("{} is not on PATH: add it to run `walle` from anywhere", dir.display());
    }
    Ok(())
}

/// Where this user's launcher entries and icons go: `$XDG_DATA_HOME`, else `~/.local/share`.
fn data_home() -> Result<PathBuf, String> {
    // The specification says to ignore a relative path.
    match std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|dir| dir.is_absolute()) {
        Some(dir) => Ok(dir),
        None => Ok(home()?.join(".local").join("share")),
    }
}

/// Add the executable to the app launcher: the packages' `walle.desktop` and icon, under `data`.
fn install_launcher(exe: &Path, data: &Path) -> Result<(), String> {
    let exe = std::path::absolute(exe).map_err(|e| format!("finding {}: {e}", exe.display()))?;
    let source = root().join("packaging/linux/walle.desktop");
    let packaged = std::fs::read_to_string(&source).map_err(|e| format!("reading {}: {e}", source.display()))?;
    let logo = root().join("assets/logo.svg");
    let icon = std::fs::read(&logo).map_err(|e| format!("reading {}: {e}", logo.display()))?;

    // The icon first, so that it is there when the launcher notices the entry.
    write(&data.join("icons/hicolor/scalable/apps/walle.svg"), &icon)?;
    write(&data.join("applications/walle.desktop"), desktop_entry(&packaged, &exe)?.as_bytes())
}

fn write(path: &Path, contents: &[u8]) -> Result<(), String> {
    let dir = path.parent().expect("a file in a folder");
    std::fs::create_dir_all(dir).map_err(|e| format!("creating {}: {e}", dir.display()))?;
    std::fs::write(path, contents).map_err(|e| format!("writing {}: {e}", path.display()))?;
    println!("Installed {}", path.display());
    Ok(())
}

/// The packaged entry, starting `exe` by its full path: the desktop session's PATH often
/// lacks `~/.local/bin`, even where the shell's has it.
fn desktop_entry(packaged: &str, exe: &Path) -> Result<String, String> {
    const EXEC: &str = "Exec=walle\n";
    if !packaged.contains(EXEC) {
        return Err("packaging/linux/walle.desktop has no `Exec=walle` line".into());
    }
    let exe = exe.to_str().ok_or_else(|| format!("{} is not UTF-8, which a .desktop file must be", exe.display()))?;
    Ok(packaged.replacen(EXEC, &format!("Exec={}\n", exec_quote(exe)), 1))
}

/// `path` as a quoted argument of an `Exec` key. A backslash is escaped twice, once for the
/// quotes and once because the value is a string; `%` would start a field code.
fn exec_quote(path: &str) -> String {
    let mut quoted = String::from("\"");
    for c in path.chars() {
        match c {
            '\\' => quoted.push_str(r"\\\\"),
            '"' | '`' | '$' => {
                quoted.push_str(r"\\");
                quoted.push(c);
            }
            '%' => quoted.push_str("%%"),
            '\n' => quoted.push_str(r"\n"),
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

/// Put `new` where `target` is. A running .exe cannot be overwritten on Windows but can be
/// renamed, so the old one is moved to `walle.exe.old` first: the name walle's own updater
/// uses, which walle removes when it next starts.
fn replace(new: &Path, target: &Path) -> std::io::Result<()> {
    if cfg!(windows) && target.exists() {
        let mut old = target.as_os_str().to_owned();
        old.push(".old");
        let old = PathBuf::from(old);
        // One left by an earlier install, of a walle that has stopped since.
        let _ = std::fs::remove_file(&old);
        std::fs::rename(target, &old)?;
        if let Err(e) = std::fs::rename(new, target) {
            let _ = std::fs::rename(&old, target);
            return Err(e);
        }
        // Goes only if that walle is not running; otherwise it stays for the next start.
        let _ = std::fs::remove_file(&old);
        return Ok(());
    }
    std::fs::rename(new, target)
}

fn on_path(dir: &Path) -> bool {
    let wanted = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|p| std::fs::canonicalize(&p).unwrap_or(p) == wanted))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_packaged_entry_starts_the_installed_executable() {
        let packaged = include_str!("../../packaging/linux/walle.desktop");
        let entry = desktop_entry(packaged, Path::new("/home/ada/.local/bin/walle")).unwrap();
        assert!(entry.contains("\nExec=\"/home/ada/.local/bin/walle\"\n"), "{entry}");
        assert_eq!(entry.lines().count(), packaged.lines().count());
        assert!(desktop_entry("[Desktop Entry]\n", Path::new("/walle")).is_err());
    }

    #[test]
    fn exec_paths_are_escaped() {
        assert_eq!(exec_quote("/a b/100%/walle"), r#""/a b/100%%/walle""#);
        assert_eq!(exec_quote(r"/a$b\c"), r#""/a\\$b\\\\c""#);
    }
}

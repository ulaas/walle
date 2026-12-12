//! Development tasks, run as `cargo xtask <task>` (the alias is in `.cargo/config.toml`).
//!
//! `install` builds walle in release mode and copies the executable to `~/.local/bin`.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const USAGE: &str = "\
Usage: cargo xtask <task>

Tasks:
  install [--dir <folder>]   Build walle in release mode and copy it to ~/.local/bin,
                             or to <folder>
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
    if !on_path(dir) {
        println!("{} is not on PATH: add it to run `walle` from anywhere", dir.display());
    }
    Ok(())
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

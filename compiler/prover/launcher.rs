//! The native distribution contains the compiler and its proof dependencies.
//! Materialize this exact release once, then replace the launcher with the CLI.
use std::{
    env, fs,
    io::{self, Write},
    os::unix::{fs::DirBuilderExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

fn unpack(dir: &Path) -> io::Result<()> {
    let mut tar = Command::new("tar")
        .args(["-xzf", "-", "-C"])
        .arg(dir)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::piped())
        .spawn()?;
    let sent = tar
        .stdin
        .take()
        .unwrap()
        .write_all(include_bytes!(env!("BUNDLE_PATH")));
    let status = tar.wait()?;
    sent?;
    if !status.success() {
        return Err(io::Error::other("could not unpack compiler resources"));
    }
    Ok(())
}

fn cache_dir() -> io::Result<PathBuf> {
    #[cfg(target_os = "linux")]
    if let Some(path) = env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        return Ok(path);
    }
    let home = env::var_os("HOME").ok_or_else(|| io::Error::other("HOME is unset"))?;
    let base = PathBuf::from(home);
    if !base.is_absolute() {
        return Err(io::Error::other("HOME must be an absolute path"));
    }
    Ok(base.join(if cfg!(target_os = "macos") {
        "Library/Caches"
    } else {
        ".cache"
    }))
}

fn compiler() -> io::Result<Command> {
    let cache = cache_dir()?.join("rattle-soroban");
    let release = cache.join(env!("BUNDLE_ID"));
    let cli = release.join("bin/rattle-soroban");
    let mut command = Command::new(&cli);
    #[cfg(target_os = "linux")]
    {
        // Use only this release's libraries for both the CLI and optimizer.
        // The dynamic loader interprets path separators and expands $ tokens.
        if release.to_string_lossy().contains([':', ';', '$']) {
            return Err(io::Error::other(
                "Set XDG_CACHE_HOME to a path without ':', ';' or '$'",
            ));
        }
        command.env("LD_LIBRARY_PATH", release.join("lib"));
    }
    command.args(env::args_os().skip(1));
    if !cli.is_file() {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&cache)?;
        let staging = cache.join(format!(".unpacking-{}", std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&staging)?;
        // Only expose a complete bundle, even during concurrent first use.
        if let Err(e) = unpack(&staging).and_then(|_| fs::rename(&staging, &release)) {
            let _ = fs::remove_dir_all(staging);
            if !cli.is_file() {
                return Err(e);
            }
        }
    }
    Ok(command)
}

fn main() -> io::Result<()> {
    Err(compiler()?.exec())
}

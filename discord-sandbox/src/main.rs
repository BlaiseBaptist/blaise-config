//! Runs Discord in bubblewrap with next to no privileges. See README.md.
//!
//! One binary plays three parts: the launcher outside the sandbox, the
//! supervisor inside it (`--inside`), and the sandbox's `xdg-open`.

mod sandbox;
mod wayland;

use std::env;
use std::fs::{self, File, TryLockError};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio, exit};
use std::thread;
use std::time::Duration;

use wl_proxy::baseline::Baseline;
use wl_proxy::simple::SimpleProxy;

type Result<T> = std::result::Result<T, String>;

/// Where the sandbox finds this binary and its sockets.
const INSIDE: &str = "/run/discord-sandbox";
const DISCORD: &str = "/usr/bin/discord";
const MAX_MESSAGE: u64 = 16 * 1024;

fn main() {
    let mut args = env::args();
    let name = args.next().unwrap_or_default();
    let args: Vec<String> = args.collect();
    let result = if Path::new(&name)
        .file_name()
        .is_some_and(|n| n == "xdg-open")
    {
        ask_to_open(args)
    } else if args.first().is_some_and(|a| a == "--inside") {
        supervise(&args[1..])
    } else {
        launch(args)
    };
    if let Err(e) = result {
        eprintln!("discord-sandbox: {e}");
        if !Path::new(INSIDE).exists() {
            // Started from a menu, stderr goes nowhere.
            let _ = Command::new("notify-send")
                .args(["-a", "discord-sandbox", "Discord didn't start", &e])
                .status();
        }
        exit(1);
    }
}

fn context<T, E: std::fmt::Display>(r: std::result::Result<T, E>, what: &str) -> Result<T> {
    r.map_err(|e| format!("{what}: {e}"))
}

// ----------------------------------------------------------------- outside

fn launch(args: Vec<String>) -> Result<()> {
    let runtime = PathBuf::from(context(env::var("XDG_RUNTIME_DIR"), "XDG_RUNTIME_DIR")?);
    let home = PathBuf::from(context(env::var("HOME"), "HOME")?);
    let dir = runtime.join("discord-sandbox");
    context(
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir),
        "creating the runtime directory",
    )?;
    let launch_sock = dir.join("launch");

    let lock = context(File::create(dir.join("lock")), "opening the lock")?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return hand_over(&launch_sock, &args),
        Err(TryLockError::Error(e)) => return Err(format!("locking: {e}")),
    }
    let profile = home.join(".config/discord");
    clear_stale_singleton(&profile)?;

    let launches = listen(&launch_sock)?;
    let open_sock = dir.join("open");
    let opens = listen(&open_sock)?;
    thread::spawn(move || open_links(opens));

    let proxy = context(
        SimpleProxy::new(Baseline::V6),
        "starting the Wayland filter",
    )?;
    let wayland = runtime.join(proxy.display());
    // Dropping `_bus` would close the pipe that keeps the D-Bus filter alive.
    let (bus, _bus) = match sandbox::start_bus_filter(&dir)? {
        Some((path, pipe)) => (Some(path), Some(pipe)),
        None => (None, None),
    };

    let mut command = sandbox::bwrap(&sandbox::Shared {
        home: &home,
        profile: &profile,
        runtime: &runtime,
        wayland: &wayland,
        open: &open_sock,
        bus: bus.as_deref(),
        launches: launches.as_raw_fd(),
    })?;
    command
        .arg("--inside")
        .arg(launches.as_raw_fd().to_string())
        .args(&args);
    // bwrap dies with the thread that started it, so this must be the main one.
    let mut child = context(command.spawn(), "starting bwrap")?;
    drop(launches);
    thread::spawn(move || {
        let code = match child.wait() {
            Ok(s) => s.code().unwrap_or(128 + s.signal().unwrap_or(0)),
            Err(_) => 1,
        };
        for path in [&wayland, &wayland.with_extension("lock"), &launch_sock] {
            let _ = fs::remove_file(path);
        }
        exit(code);
    });
    Err(format!(
        "the Wayland filter stopped: {}",
        proxy.run(|| wayland::Display)
    ))
}

fn listen(path: &Path) -> Result<UnixListener> {
    let _ = fs::remove_file(path);
    context(UnixListener::bind(path), "creating a socket")
}

/// Discord is already running, so let that one deal with the arguments. With
/// none it just shows its window.
fn hand_over(socket: &Path, args: &[String]) -> Result<()> {
    let mut stream = context(
        UnixStream::connect(socket),
        "Discord is running but can't be reached",
    )?;
    context(
        stream.write_all(args.join("\0").as_bytes()),
        "passing the arguments on",
    )
}

/// Chromium's profile lock names a host and pid. One left by an earlier
/// sandbox means nothing, as we hold our own lock; one held by a Discord
/// outside the sandbox must be respected.
fn clear_stale_singleton(profile: &Path) -> Result<()> {
    if let Ok(target) = fs::read_link(profile.join("SingletonLock")) {
        let target = target.to_string_lossy().into_owned();
        let host = fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
        if let Some((owner, pid)) = target.rsplit_once('-')
            && owner == host.trim()
            && fs::read_to_string(format!("/proc/{pid}/comm"))
                .is_ok_and(|c| c.trim().eq_ignore_ascii_case("discord"))
        {
            return Err("Discord is running outside the sandbox. Quit it first.".into());
        }
    }
    for name in ["SingletonLock", "SingletonCookie", "SingletonSocket"] {
        let _ = fs::remove_file(profile.join(name));
    }
    Ok(())
}

/// Opens web links for the sandbox, and nothing but web links.
fn open_links(listener: UnixListener) {
    for stream in listener.incoming().flatten() {
        let Some(url) = read_message(stream) else {
            continue;
        };
        if is_web_link(&url) {
            let _ = Command::new("xdg-open")
                .arg(&url)
                .stdin(Stdio::null())
                .spawn()
                .map(|mut c| thread::spawn(move || c.wait()));
        } else {
            eprintln!("discord-sandbox: refused to open {url:?}");
        }
    }
}

fn is_web_link(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    (lower.starts_with("https://") || lower.starts_with("http://"))
        && !url.chars().any(|c| c.is_control() || c.is_whitespace())
}

fn read_message(stream: UnixStream) -> Option<String> {
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut text = String::new();
    stream.take(MAX_MESSAGE).read_to_string(&mut text).ok()?;
    Some(text)
}

// ------------------------------------------------------------------ inside

fn ask_to_open(args: Vec<String>) -> Result<()> {
    let url = args.first().ok_or("usage: xdg-open <url>")?;
    let mut stream = context(
        UnixStream::connect(Path::new(INSIDE).join("open")),
        "reaching the launcher",
    )?;
    context(stream.write_all(url.as_bytes()), "sending the link")
}

/// Starts Discord, and again for every later launch: Discord's own
/// single-instance check only works between processes in the same sandbox.
/// Returns, which ends the sandbox, once everything has quit.
fn supervise(args: &[String]) -> Result<()> {
    let (fd, args) = args.split_first().ok_or("missing socket")?;
    let fd = context(fd.parse(), "parsing the socket")?;
    // SAFETY: the launcher left this descriptor open for us alone.
    let launches = unsafe { UnixListener::from_raw_fd(fd) };
    // SAFETY: plain syscalls. Keep the socket from Discord, and collect the
    // processes it detaches.
    unsafe {
        libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
        libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1);
    }
    context(Command::new(DISCORD).args(args).spawn(), DISCORD)?;
    thread::spawn(move || {
        for stream in launches.incoming().flatten() {
            if let Some(text) = read_message(stream) {
                let args = text.split('\0').filter(|a| !a.is_empty());
                let _ = Command::new(DISCORD).args(args).spawn();
            }
        }
    });
    loop {
        // SAFETY: waits for any child and discards its status.
        if unsafe { libc::waitpid(-1, std::ptr::null_mut(), 0) } < 0
            && io::Error::last_os_error().raw_os_error() == Some(libc::ECHILD)
        {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::is_web_link;

    #[test]
    fn only_web_links_open() {
        assert!(is_web_link("https://example.com/a?b=c"));
        assert!(is_web_link("HTTP://example.com"));
        for bad in [
            "file:///etc/passwd",
            "steam://run/1",
            "--help",
            "https://a b",
            "https://a\nfile:///x",
            "",
        ] {
            assert!(!is_web_link(bad), "{bad:?}");
        }
    }
}

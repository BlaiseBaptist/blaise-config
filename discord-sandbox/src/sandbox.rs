//! What the sandbox contains. Anything not listed here doesn't exist in it.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::{self, PipeReader, Read};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::{INSIDE, Result, context};

pub struct Shared<'a> {
    pub home: &'a Path,
    pub profile: &'a Path,
    pub runtime: &'a Path,
    pub wayland: &'a Path,
    pub open: &'a Path,
    pub bus: Option<&'a Path>,
    pub launches: RawFd,
}

/// Starts a D-Bus filter that only reaches notifications and the tray. The
/// filter stops when the returned pipe closes.
pub fn start_bus_filter(dir: &Path) -> Result<Option<(PathBuf, PipeReader)>> {
    let Ok(address) = env::var("DBUS_SESSION_BUS_ADDRESS") else {
        return Ok(None);
    };
    let path = dir.join("bus");
    let _ = fs::remove_file(&path);
    let (mut reader, writer) = context(io::pipe(), "creating a pipe")?;
    let fd = writer.as_raw_fd();
    let mut command = Command::new("xdg-dbus-proxy");
    command
        .arg(format!("--fd={fd}"))
        .arg(address)
        .arg(&path)
        .args([
            "--filter",
            "--talk=org.freedesktop.Notifications",
            "--talk=org.kde.StatusNotifierWatcher",
        ])
        .stdin(Stdio::null());
    inherit(&mut command, fd);
    match command.spawn() {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            eprintln!(
                "discord-sandbox: xdg-dbus-proxy isn't installed, \
                 so Discord gets no notifications or tray icon"
            );
            return Ok(None);
        }
        Err(e) => return Err(format!("starting xdg-dbus-proxy: {e}")),
    }
    drop(writer);
    // It writes a byte once the socket is there.
    context(reader.read_exact(&mut [0]), "xdg-dbus-proxy failed")?;
    Ok(Some((path, reader)))
}

fn inherit(command: &mut Command, fd: RawFd) {
    // SAFETY: fcntl is async-signal-safe.
    unsafe {
        command.pre_exec(move || match libc::fcntl(fd, libc::F_SETFD, 0) {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        });
    }
}

/// Cuts the sandbox off from abstract Unix sockets outside it. They belong to
/// the network namespace, which Discord shares, so no mount can hide them, and
/// Xwayland's is one: through it any program can watch every X11 window.
fn block_abstract_sockets() -> io::Result<()> {
    #[repr(C)]
    struct RulesetAttr {
        access_fs: u64,
        access_net: u64,
        scoped: u64,
    }
    const SCOPE_ABSTRACT_UNIX_SOCKET: u64 = 1;
    let attr = RulesetAttr {
        access_fs: 0,
        access_net: 0,
        scoped: SCOPE_ABSTRACT_UNIX_SOCKET,
    };
    // SAFETY: plain syscalls on a valid struct; async-signal-safe.
    unsafe {
        if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
            return Err(io::Error::last_os_error());
        }
        let ruleset = libc::syscall(
            libc::SYS_landlock_create_ruleset,
            &attr,
            size_of::<RulesetAttr>(),
            0,
        );
        if ruleset < 0 || libc::syscall(libc::SYS_landlock_restrict_self, ruleset, 0) != 0 {
            return Err(io::Error::last_os_error());
        }
        libc::close(ruleset as i32);
    }
    Ok(())
}

pub fn bwrap(shared: &Shared) -> Result<Command> {
    let inside = Path::new(INSIDE);
    let mut c = Command::new("bwrap");
    inherit(&mut c, shared.launches);
    // SAFETY: only makes async-signal-safe calls. If the kernel is too old
    // for this, Discord doesn't start.
    unsafe { c.pre_exec(block_abstract_sockets) };
    c.stdin(Stdio::null());

    // The network stays shared, as Discord is nothing without it. Nested user
    // namespaces stay allowed for Chromium's own sandbox.
    c.args(["--unshare-user", "--unshare-pid", "--unshare-ipc"]);
    c.args(["--unshare-uts", "--hostname", "discord"]);
    c.args(["--unshare-cgroup-try", "--die-with-parent", "--new-session"]);

    c.args(["--ro-bind", "/usr", "/usr"]);
    for (target, link) in [
        ("usr/bin", "/bin"),
        ("usr/bin", "/sbin"),
        ("usr/lib", "/lib"),
        ("usr/lib", "/lib64"),
    ] {
        c.args(["--symlink", target, link]);
    }
    for path in [
        "/etc/ld.so.cache",
        "/etc/fonts",
        "/etc/ssl",
        "/etc/ca-certificates",
        "/etc/nsswitch.conf",
        "/etc/resolv.conf",
        "/etc/passwd",
        "/var/cache/fontconfig",
    ] {
        c.args(["--ro-bind-try", path, path]);
    }
    // Chromium reads the time zone's name from the link itself.
    if let Ok(zone) = fs::read_link("/etc/localtime") {
        c.arg("--symlink").arg(zone).arg("/etc/localtime");
    }
    c.args(["--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp"]);
    gpu(&mut c);

    c.args(["--perms", "0700", "--tmpfs"]).arg(shared.home);
    bind(&mut c, shared.profile);
    bind(&mut c, &shared.home.join("Downloads"));
    bind(&mut c, &shared.home.join(".config/Vencord"));
    // Discord's file picker is GTK's, which is light unless this says otherwise.
    let gtk = shared.home.join(".config/gtk-3.0/settings.ini");
    c.arg("--ro-bind-try").args([&gtk, &gtk]);

    c.args(["--perms", "0700", "--tmpfs"]).arg(shared.runtime);
    let pulse = shared.runtime.join("pulse/native");
    c.arg("--ro-bind-try").arg(&pulse).arg(&pulse);
    c.arg("--ro-bind").args([shared.wayland, shared.wayland]);
    c.arg("--ro-bind").arg(shared.open).arg(inside.join("open"));
    if let Some(bus) = shared.bus {
        c.arg("--ro-bind").arg(bus).arg(inside.join("bus"));
    }
    let program = inside.join("bin/discord-sandbox");
    let this = context(env::current_exe(), "finding this program")?;
    c.arg("--ro-bind").arg(this).arg(&program);
    c.args(["--symlink", "discord-sandbox"])
        .arg(inside.join("bin/xdg-open"));
    c.arg("--chdir").arg(shared.home);

    c.arg("--clearenv");
    let mut set = |key: &str, value: OsString| {
        c.arg("--setenv").arg(key).arg(value);
    };
    set("PATH", format!("{INSIDE}/bin:/usr/bin").into());
    set("HOME", shared.home.into());
    set("XDG_RUNTIME_DIR", shared.runtime.into());
    set("XDG_SESSION_TYPE", "wayland".into());
    set("WAYLAND_DISPLAY", shared.wayland.into());
    let mut pulse_server = OsString::from("unix:");
    pulse_server.push(&pulse);
    set("PULSE_SERVER", pulse_server);
    if shared.bus.is_some() {
        set(
            "DBUS_SESSION_BUS_ADDRESS",
            format!("unix:path={INSIDE}/bus").into(),
        );
    }
    for key in [
        "LANG",
        "LC_ALL",
        "LC_TIME",
        "USER",
        "XCURSOR_SIZE",
        "XCURSOR_THEME",
    ] {
        if let Some(value) = env::var_os(key) {
            set(key, value);
        }
    }

    c.arg("--").arg(program);
    Ok(c)
}

fn bind(c: &mut Command, path: &Path) {
    c.arg("--bind-try").args([path, path]);
}

/// Render nodes only: they draw but can't see or change what's on screen.
fn gpu(c: &mut Command) {
    let nodes = fs::read_dir("/dev/dri").into_iter().flatten().flatten();
    for node in nodes {
        let name = node.file_name().to_string_lossy().into_owned();
        if !name.starts_with("renderD") {
            continue;
        }
        c.arg("--dev-bind").args([node.path(), node.path()]);
        // libdrm finds the driver through /sys/dev/char/<major>:<minor>.
        let class = Path::new("/sys/class/drm").join(&name);
        if let (Ok(number), Ok(drm), Ok(device)) = (
            fs::read_to_string(class.join("dev")),
            fs::canonicalize(&class),
            fs::canonicalize(class.join("device")),
        ) {
            c.arg("--ro-bind").args([&device, &device]);
            c.arg("--symlink")
                .arg(drm)
                .arg(format!("/sys/dev/char/{}", number.trim()));
        }
    }
    for name in ["nvidia0", "nvidiactl", "nvidia-modeset", "nvidia-uvm"] {
        let path = format!("/dev/{name}");
        c.args(["--dev-bind-try", &path, &path]);
    }
    // Without these NVIDIA's driver gives up and drawing falls to the CPU.
    for name in ["nvidia", "nvidia_drm", "nvidia_modeset", "nvidia_uvm"] {
        let path = format!("/sys/module/{name}");
        c.args(["--ro-bind-try", &path, &path]);
    }
}

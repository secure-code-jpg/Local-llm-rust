use crate::Result;
use std::{env, fs, io::Read, path::Path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Bootstrap,
    Sealed,
    Ui,
    Cpu,
    Gpu,
    Transfer,
}

fn value<'a>(info: &'a str, section: &str, key: &str) -> &'a str {
    let mut inside = false;
    for line in info.lines() {
        if line.starts_with('[') {
            inside = line == section;
        } else if inside
            && let Some((k, v)) = line.split_once('=')
            && k == key
        {
            return v.trim_end_matches(';');
        }
    }
    ""
}

fn info() -> Result<String> {
    const LIMIT: usize = 64 * 1024;
    let mut info = String::new();
    fs::File::open("/.flatpak-info")
        .and_then(|f| f.take(LIMIT as u64 + 1).read_to_string(&mut info))
        .map_err(|_| "Flatpak required")?;
    if info.len() > LIMIT {
        return Err("oversized Flatpak context");
    }
    Ok(info)
}

pub fn valid_display(name: &str) -> bool {
    name.starts_with("wayland-")
        && (9..=80).contains(&name.len())
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
}

pub fn network_granted() -> Result<bool> {
    Ok(value(&info()?, "[Context]", "shared") == "network")
}

// Secureblue supplies the library through a system Flatpak override. Only the
// outer process can see that mount. Never accept a preload list or extra grant.
fn allocator_mount(role: Role, filesystems: &str, preload: &str) -> bool {
    role == Role::Bootstrap
        && filesystems == "host-os:ro"
        && matches!(
            preload,
            "/var/run/host/usr/lib64/libhardened_malloc.so"
                | "/var/run/host/usr/lib64/glibc-hwcaps/x86-64-v2/libhardened_malloc.so"
                | "/var/run/host/usr/lib64/glibc-hwcaps/x86-64-v3/libhardened_malloc.so"
                | "/var/run/host/usr/lib64/glibc-hwcaps/x86-64-v4/libhardened_malloc.so"
        )
}

pub fn context(role: Role) -> Result<()> {
    let info = info()?;
    let child = !matches!(role, Role::Bootstrap | Role::Sealed);
    let display = !child || role == Role::Ui;
    let gpu = display || role == Role::Gpu;
    if child != (value(&info, "[Instance]", "sandbox") == "true") {
        return Err("unexpected sandbox mode");
    }
    if child {
        if Path::new("/run/flatpak/bus")
            .try_exists()
            .map_err(|_| "cannot check session bus")?
        {
            return Err("session bus exposed");
        }
        if Path::new("/run/dbus/system_bus_socket")
            .try_exists()
            .map_err(|_| "cannot check system bus")?
        {
            return Err("system bus exposed");
        }
        if env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some() {
            return Err("session address inherited");
        }
    }
    if !child && value(&info, "[Instance]", "session-bus-proxy") != "true" {
        return Err("filtered bus required");
    }
    let field = |key| value(&info, "[Context]", key);
    if field("sockets") != if display { "wayland" } else { "" } {
        return Err("unexpected display grants");
    }
    if field("devices") != if gpu { "dri" } else { "" } {
        return Err("unexpected device grants");
    }
    let filesystems = field("filesystems");
    if !field("features").is_empty()
        || (!filesystems.is_empty()
            && !env::var("LD_PRELOAD").is_ok_and(|path| {
                allocator_mount(role, filesystems, &path) && Path::new(&path).is_file()
            }))
    {
        return Err("unexpected filesystem or features");
    }
    if child {
        if field("shared")
            != if role == Role::Transfer {
                "network"
            } else {
                ""
            }
        {
            return Err("unexpected network or IPC grant");
        }
        if env::var_os("DISPLAY").is_some() || display != env::var_os("WAYLAND_DISPLAY").is_some() {
            return Err("unexpected display environment");
        }
        if !gpu && Path::new("/dev/dri").try_exists().unwrap_or(true) {
            return Err("unexpected DRI access");
        }
    } else if !matches!(field("shared"), "" | "network") {
        return Err("unexpected parent sharing");
    }
    Ok(())
}

#[test]
fn only_the_outer_allocator_can_use_the_read_only_os_mount() {
    const LIB: &str = "/var/run/host/usr/lib64/glibc-hwcaps/x86-64-v3/libhardened_malloc.so";
    assert!(allocator_mount(Role::Bootstrap, "host-os:ro", LIB));
    for role in [Role::Ui, Role::Transfer, Role::Cpu, Role::Gpu] {
        assert!(!allocator_mount(role, "host-os:ro", LIB));
    }
    for grant in ["host-os", "host-os:rw", "host:ro", "host-os:ro;home:ro"] {
        assert!(!allocator_mount(Role::Bootstrap, grant, LIB));
    }
    for path in ["", "/tmp/libhardened_malloc.so", &format!("{LIB}:other.so")] {
        assert!(!allocator_mount(Role::Bootstrap, "host-os:ro", path));
    }
}

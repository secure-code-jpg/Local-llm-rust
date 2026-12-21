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

pub fn network_granted() -> Result<bool> {
    Ok(value(&info()?, "[Context]", "shared") == "network")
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
    if !field("filesystems").is_empty() || !field("features").is_empty() {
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

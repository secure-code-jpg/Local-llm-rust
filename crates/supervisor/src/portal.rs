//! Only this module has the portal connection. No caller-provided command,
//! environment, D-Bus address, file number, or sandbox option crosses this API.
use gio::{DBusCallFlags, DBusConnection, DBusConnectionFlags, UnixFDList, glib, prelude::*};
use glib::{Variant, variant::Handle};
use sandbox::{Result, Role};
use std::{cell::RefCell, collections::BTreeMap, os::fd::AsFd, rc::Rc};

const BUS: &str = "unix:path=/run/flatpak/bus";
const NAME: &str = "org.freedesktop.portal.Flatpak";
const PATH: &str = "/org/freedesktop/portal/Flatpak";
const CLEAR_ENV: u32 = 1;
const SANDBOX: u32 = 4;
const NO_NETWORK: u32 = 8;
const WATCH_BUS: u32 = 16;
const DISPLAY: u32 = 1;
const DRI: u32 = 4;

fn flags(role: Role, network: bool, model: bool) -> Result<(u32, u32)> {
    let shares = match (role, model) {
        (Role::Ui, false) => DISPLAY | DRI,
        (Role::Cpu, true) => 0,
        (Role::Gpu, true) => DRI,
        (Role::Transfer, false) if network => 0,
        _ => return Err("invalid role or missing grant"),
    };
    let offline = if role == Role::Transfer {
        0
    } else {
        NO_NETWORK
    };
    Ok((CLEAR_ENV | SANDBOX | WATCH_BUS | offline, shares))
}

fn address(value: &str) -> Result<&'static str> {
    if value == BUS {
        Ok(BUS)
    } else {
        Err("filtered bus address required")
    }
}

fn valid_display(name: &str) -> bool {
    name.starts_with("wayland-")
        && (9..=80).contains(&name.len())
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
}

fn compatible(version: u32, unix_fds: bool) -> Result<()> {
    if version < 8 || !unix_fds {
        return Err("incompatible portal");
    }
    Ok(())
}

pub(super) fn confirm_closed(
    output: &std::io::PipeReader,
    timeout: std::time::Duration,
) -> Result<()> {
    use rustix::event::{PollFd, PollFlags, poll};
    // POLLHUP also works with unread bytes or a blocked response reader.
    let mut fds = [PollFd::new(output, PollFlags::empty())];
    let limit = timeout.try_into().map_err(|_| "exit deadline")?;
    poll(&mut fds, Some(&limit)).map_err(|_| "exit pipe unavailable")?;
    if !fds[0].revents().contains(PollFlags::HUP) {
        return Err("worker pipe still open");
    }
    Ok(())
}

// Do not forward native runtime, driver or HTTP diagnostics to the
// caller's terminal. Only bounded, typed results cross the worker pipes.
pub(super) fn silent() -> Result<std::fs::File> {
    std::fs::File::options()
        .write(true)
        .open("/dev/null")
        .map_err(|_| "worker diagnostics")
}

pub struct Portal {
    connection: DBusConnection,
    exits: Rc<RefCell<BTreeMap<u32, Option<u32>>>>,
    _subscription: gio::SignalSubscription,
}

impl Portal {
    pub fn connect() -> Result<Self> {
        let value = std::env::var("DBUS_SESSION_BUS_ADDRESS").map_err(|_| "missing bus")?;
        let connection = DBusConnection::for_address_sync(
            address(&value)?,
            DBusConnectionFlags::AUTHENTICATION_CLIENT
                | DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
            None,
            gio::Cancellable::NONE,
        )
        .map_err(|_| "cannot connect to filtered bus")?;
        sandbox::seal()?;
        connection.set_exit_on_close(true);
        let reply = connection
            .call_sync(
                Some(NAME),
                PATH,
                "org.freedesktop.DBus.Properties",
                "Get",
                Some(&(NAME, "version").to_variant()),
                None,
                DBusCallFlags::NONE,
                5000,
                gio::Cancellable::NONE,
            )
            .map_err(|_| "Flatpak portal unavailable")?;
        let version = reply
            .get::<(Variant,)>()
            .and_then(|(v,)| v.get::<u32>())
            .ok_or("invalid portal version")?;
        compatible(
            version,
            connection
                .capabilities()
                .contains(gio::DBusCapabilityFlags::UNIX_FD_PASSING),
        )?;
        let exits = Rc::new(RefCell::new(BTreeMap::<u32, Option<u32>>::new()));
        let results = Rc::clone(&exits);
        let subscription = connection.subscribe_to_signal(
            Some(NAME),
            Some(NAME),
            Some("SpawnExited"),
            Some(PATH),
            None,
            gio::DBusSignalFlags::NONE,
            move |signal| {
                if let Some((pid, status)) = signal.parameters.get::<(u32, u32)>()
                    && let Some(slot) = results.borrow_mut().get_mut(&pid)
                    && slot.is_none()
                {
                    *slot = Some(status);
                }
            },
        );
        Ok(Self {
            connection,
            exits,
            _subscription: subscription,
        })
    }

    pub fn spawn(
        &self,
        role: Role,
        input: impl AsFd,
        output: impl AsFd,
        diagnostics: impl AsFd,
        model: Option<std::os::fd::BorrowedFd<'_>>,
    ) -> Result<u32> {
        if self.exits.borrow().len() >= 3 {
            return Err("child limit");
        }
        let (mode, shares) = flags(role, sandbox::network_granted()?, model.is_some())?;
        #[cfg(not(feature = "proof"))]
        let command = match role {
            Role::Ui => "/app/bin/local-llm-ui",
            Role::Cpu => "/app/bin/local-llm-cpu",
            Role::Gpu => "/app/bin/local-llm-vulkan",
            Role::Transfer => "/app/bin/local-llm-transfer",
            _ => return Err("worker disabled"),
        };
        #[cfg(feature = "proof")]
        let command = match role {
            Role::Ui => "/app/bin/check-ui",
            Role::Cpu => "/app/bin/check-cpu",
            Role::Gpu => "/app/bin/check-gpu",
            Role::Transfer if std::env::var("PROOF_CASE").as_deref() == Ok("search") => {
                "/app/bin/check-search"
            }
            Role::Transfer => "/app/bin/check-transfer",
            _ => return Err("invalid proof"),
        };
        let fds = UnixFDList::new();
        let mut map = BTreeMap::new();
        map.insert(0u32, Handle(fds.append(input).map_err(|_| "stdin map")?));
        map.insert(1u32, Handle(fds.append(output).map_err(|_| "stdout map")?));
        map.insert(
            2u32,
            Handle(fds.append(diagnostics).map_err(|_| "stderr map")?),
        );
        let mut options = BTreeMap::new();
        options.insert("sandbox-flags", shares.to_variant());
        let mut remove = vec![
            "DBUS_SESSION_BUS_ADDRESS",
            "DBUS_SYSTEM_BUS_ADDRESS",
            // A system override can reapply this after CLEAR_ENV. SANDBOX
            // removes the host OS mount, so its library cannot load here.
            "LD_PRELOAD",
            "DISPLAY",
            "http_proxy",
            "https_proxy",
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "ALL_PROXY",
            "all_proxy",
            "NO_PROXY",
            "no_proxy",
        ];
        if role != Role::Ui {
            remove.push("WAYLAND_DISPLAY");
        }
        options.insert("unset-env", remove.to_variant());
        if let Some(file) = model {
            let fd = Handle(fds.append(file).map_err(|_| "model map")?);
            options.insert("sandbox-expose-fd-ro", vec![fd].to_variant());
        }
        let mut env = BTreeMap::<&str, &str>::new();
        let display;
        if role == Role::Ui {
            display = std::env::var("WAYLAND_DISPLAY").map_err(|_| "missing Wayland socket")?;
            if !valid_display(&display) {
                return Err("invalid Wayland socket name");
            }
            env.insert("WAYLAND_DISPLAY", display.as_str());
            if std::env::var("WAYLAND_DEBUG").as_deref() == Ok("client") {
                env.insert("WAYLAND_DEBUG", "client");
            }
        }
        let args = (
            b"/\0".to_vec(),
            vec![format!("{command}\0").into_bytes()],
            map,
            env,
            mode,
            options,
        )
            .to_variant();
        let (answer, returned) = self
            .connection
            .call_with_unix_fd_list_sync(
                Some(NAME),
                PATH,
                NAME,
                "Spawn",
                Some(&args),
                None,
                DBusCallFlags::NONE,
                10000,
                Some(&fds),
                gio::Cancellable::NONE,
            )
            .map_err(|_| "portal rejected spawn")?;
        if returned.is_some_and(|list| list.length() != 0) {
            return Err("unexpected response descriptors");
        }
        let (pid,) = answer.get::<(u32,)>().ok_or("invalid spawn response")?;
        if pid == 0 || self.exits.borrow_mut().insert(pid, None).is_some() {
            return Err("invalid process identifier");
        }
        Ok(pid)
    }

    // The launcher can exit before the sandboxed worker. Require both the
    // matching portal exit and closure of all writers on this attempt's pipe.
    pub fn reap_worker(&self, pid: u32, output: &std::io::PipeReader) -> Result<u32> {
        use std::time::{Duration, Instant};
        let start = Instant::now();
        let context = glib::MainContext::default();
        for (seconds, signal) in [(2, Some(15)), (3, Some(9)), (6, None)] {
            let deadline = start + Duration::from_secs(seconds);
            loop {
                context.iteration(false);
                if let Some(status) = self.take_exit(pid)? {
                    confirm_closed(
                        output,
                        (start + Duration::from_secs(6)).saturating_duration_since(Instant::now()),
                    )?;
                    return Ok(status);
                }
                let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                    break;
                };
                let timer = glib::timeout_source_new(
                    left.max(Duration::from_millis(1)),
                    None,
                    glib::Priority::DEFAULT,
                    || glib::ControlFlow::Break,
                );
                timer.attach(Some(&context));
                context.iteration(true);
                timer.destroy();
            }
            if let Some(signal) = signal {
                self.signal_group(pid, signal)?;
            }
        }
        Err("worker exit unconfirmed")
    }

    pub fn take_exit(&self, pid: u32) -> Result<Option<u32>> {
        if self.connection.is_closed() {
            return Err("lost portal");
        }
        let mut exits = self.exits.borrow_mut();
        let status = *exits.get(&pid).ok_or("untracked process")?;
        if status.is_some() {
            exits.remove(&pid);
        }
        Ok(status)
    }

    pub fn terminate(&self, pid: u32) -> Result<()> {
        self.signal_group(pid, 9)
    }

    fn signal_group(&self, pid: u32, signal: u32) -> Result<()> {
        if !self.exits.borrow().contains_key(&pid) {
            return Err("untracked process");
        }
        // Spawn returns the launcher PID. Killing only the launcher leaves the
        // sandboxed helper alive. Target the dedicated group created by the
        // portal, just as WATCH_BUS does. Still require SpawnExited and pipe
        // closure before releasing the transfer slot.
        let _ = self.connection.call_sync(
            Some(NAME),
            PATH,
            NAME,
            "SpawnSignal",
            Some(&(pid, signal, true).to_variant()),
            None,
            DBusCallFlags::NONE,
            2000,
            gio::Cancellable::NONE,
        );
        Ok(())
    }

    pub fn wait(&self, pid: u32) -> Result<u32> {
        loop {
            let status = *self.exits.borrow().get(&pid).ok_or("untracked process")?;
            if let Some(status) = status {
                self.exits.borrow_mut().remove(&pid);
                return Ok(status);
            }
            if self.connection.is_closed() {
                return Err("lost portal");
            }
            glib::MainContext::default().iteration(true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_filtered_bus() {
        for bad in [
            "",
            "autolaunch:",
            "tcp:host=localhost",
            "unix:abstract=anything",
            "unix:path=/run/flatpak/bus;autolaunch:",
        ] {
            assert!(address(bad).is_err());
        }
    }
    #[test]
    fn display_is_a_single_socket_name() {
        assert!(valid_display("wayland-0"));
        assert!(valid_display("wayland-test"));
        for bad in ["wayland-", "/tmp/wayland-0", "wayland-a/b", "wayland-:0"] {
            assert!(!valid_display(bad));
        }
    }

    #[test]
    fn incompatible_portal_is_fatal() {
        assert!(compatible(7, true).is_err());
        assert!(compatible(8, false).is_err());
        assert!(compatible(8, true).is_ok());
    }
    #[test]
    fn fixed_profiles() {
        assert_eq!(flags(Role::Ui, true, false), Ok((29, 5)));
        assert_eq!(flags(Role::Cpu, true, true), Ok((29, 0)));
        assert_eq!(flags(Role::Gpu, false, true), Ok((29, 4)));
        assert_eq!(flags(Role::Transfer, true, false), Ok((21, 0)));
        assert!(flags(Role::Transfer, false, false).is_err());
        assert!(flags(Role::Transfer, true, true).is_err());
        assert!(flags(Role::Cpu, true, false).is_err());
        assert!(flags(Role::Ui, true, true).is_err());
    }

    #[test]
    fn launcher_exit_alone_does_not_release_the_worker_slot() {
        use std::{
            io::{Write, pipe},
            time::Duration,
        };
        let (reader, mut writer) = pipe().unwrap();
        writer.write_all(b"late reply").unwrap();
        assert!(confirm_closed(&reader, Duration::ZERO).is_err());
        drop(writer);
        assert!(confirm_closed(&reader, Duration::ZERO).is_ok());
    }
}

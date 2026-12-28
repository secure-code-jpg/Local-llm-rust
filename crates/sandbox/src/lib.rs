//! Process-wide restrictions. Every executable calls enter before other work.
#![deny(unsafe_code)]

#[allow(unsafe_code)]
mod os;
mod profile;
use libseccomp::{ScmpAction, ScmpArgCompare, ScmpFilterContext, ScmpSyscall};
pub use os::isolate_descriptors;
pub use profile::{Role, context, network_granted, valid_display};

pub type Result<T> = std::result::Result<T, &'static str>;

const DENY: ScmpAction = ScmpAction::Errno(libc::EPERM);

fn syscall(name: &str) -> Result<ScmpSyscall> {
    ScmpSyscall::from_name(name).map_err(|_| "unknown syscall")
}

fn apply(role: Option<Role>) -> Result<()> {
    use libseccomp::ScmpCompareOp::{Equal, Greater, Less, MaskedEqual, NotEqual};
    let mut f = ScmpFilterContext::new(ScmpAction::Allow).map_err(|_| "seccomp init")?;
    f.set_act_badarch(ScmpAction::KillProcess)
        .and_then(|f| f.set_ctl_tsync(true))
        .map_err(|_| "seccomp TSYNC unavailable")?;
    for name in [
        "execve",
        "execveat",
        "ptrace",
        "process_vm_readv",
        "process_vm_writev",
        "pidfd_getfd",
        "pidfd_send_signal",
        "io_uring_setup",
        "io_uring_enter",
        "io_uring_register",
        "setns",
        "unshare",
        "mount",
        "bpf",
        "open_by_handle_at",
        "kexec_load",
        "userfaultfd",
        "perf_event_open",
        "keyctl",
        "fork",
        "vfork",
    ] {
        f.add_rule(DENY, syscall(name)?)
            .map_err(|_| "seccomp rule")?;
    }
    // libc can retry via clone with inspectable flags when clone3 is absent.
    f.add_rule(ScmpAction::Errno(libc::ENOSYS), syscall("clone3")?)
        .map_err(|_| "clone3 rule")?;
    f.add_rule_conditional(
        DENY,
        syscall("clone")?,
        &[ScmpArgCompare::new(
            0,
            MaskedEqual(libc::CLONE_THREAD as u64),
            0,
        )],
    )
    .map_err(|_| "clone rule")?;
    let mut socket_rule = |op, value| -> Result<()> {
        f.add_rule_conditional(
            DENY,
            syscall("socket")?,
            &[ScmpArgCompare::new(0, op, value)],
        )
        .map_err(|_| "socket rule")?;
        Ok(())
    };
    match role {
        Some(Role::Bootstrap | Role::Ui) => socket_rule(NotEqual, libc::AF_UNIX as u64)?,
        Some(Role::Transfer) => {
            // Only AF_INET and AF_INET6. Each comparison is a separate deny rule.
            socket_rule(Less, libc::AF_INET as u64)?;
            for family in (libc::AF_INET + 1)..libc::AF_INET6 {
                socket_rule(Equal, family as u64)?;
            }
            socket_rule(Greater, libc::AF_INET6 as u64)?;
        }
        _ => {
            for name in ["socket", "connect", "bind", "listen", "accept", "accept4"] {
                f.add_rule(DENY, syscall(name)?)
                    .map_err(|_| "sealed socket rule")?;
            }
        }
    }
    if matches!(role, Some(Role::Bootstrap | Role::Ui)) {
        f.add_rule_conditional(
            DENY,
            syscall("socketpair")?,
            &[ScmpArgCompare::new(0, NotEqual, libc::AF_UNIX as u64)],
        )
        .map_err(|_| "local socketpair rule")?;
    } else {
        f.add_rule(DENY, syscall("socketpair")?)
            .map_err(|_| "socketpair rule")?;
    }
    f.load().map_err(|_| "seccomp load")
}

/// Called before logging. Exit silently if standard descriptors aren't trustworthy.
pub fn enter(role: Role) -> Result<()> {
    if os::start().is_err() {
        std::process::exit(77);
    }
    apply(Some(role))?;
    probe(role)
}

pub fn seal() -> Result<()> {
    apply(None)?;
    probe(Role::Sealed)
}

pub fn probe(role: Role) -> Result<()> {
    if !os::alternate_io_denied() {
        return Err("alternate I/O available");
    }
    if role != Role::Transfer {
        for family in [
            libc::AF_INET,
            libc::AF_INET6,
            libc::AF_PACKET,
            libc::AF_NETLINK,
        ] {
            for kind in [libc::SOCK_STREAM, libc::SOCK_DGRAM] {
                if !os::socket_denied(family, kind) {
                    return Err("network socket available");
                }
            }
        }
    }
    if !matches!(role, Role::Bootstrap | Role::Ui)
        && !os::socket_denied(libc::AF_UNIX, libc::SOCK_STREAM)
    {
        return Err("local socket available");
    }
    Ok(())
}

pub fn pin(path: &std::path::Path) -> Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = std::fs::File::options()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
        .open(path)
        .map_err(|_| "pin failed")?;
    if !file.metadata().is_ok_and(|meta| meta.is_file()) {
        return Err("regular file required");
    }
    Ok(file)
}

/// Extra Linux x86-64 restrictions for the file broker. Publication is a
/// hard link from an unnamed, completed O_TMPFILE. It never replaces a name.
pub fn create_only() -> Result<()> {
    use libseccomp::ScmpCompareOp::MaskedEqual;
    let mut filter = ScmpFilterContext::new(ScmpAction::Allow).map_err(|_| "writer filter")?;
    filter
        .set_act_badarch(ScmpAction::KillProcess)
        .and_then(|f| f.set_ctl_tsync(true))
        .map_err(|_| "writer TSYNC")?;
    for name in [
        "creat",
        "openat2",
        "unlink",
        "unlinkat",
        "rename",
        "renameat",
        "renameat2",
        "truncate",
        "ftruncate",
        "mkdir",
        "mkdirat",
        "rmdir",
        "symlink",
        "symlinkat",
        "mknod",
        "mknodat",
        "chmod",
        "fchmod",
        "fchmodat",
        "fchmodat2",
        "chown",
        "lchown",
        "fchown",
        "fchownat",
        "setxattr",
        "lsetxattr",
        "fsetxattr",
        "removexattr",
        "lremovexattr",
        "fremovexattr",
        "utime",
        "utimes",
        "futimesat",
        "utimensat",
        "link",
        "mount_setattr",
        "move_mount",
        "open_tree",
        "fsopen",
        "fsconfig",
        "fsmount",
        "fspick",
    ] {
        filter
            .add_rule(DENY, syscall(name)?)
            .map_err(|_| "writer rule")?;
    }
    for (name, arg) in [("open", 1), ("openat", 2)] {
        // The kernel rejects the internal __O_TMPFILE bit without O_DIRECTORY.
        let tmp = libc::O_TMPFILE & !libc::O_DIRECTORY;
        for (mask, value) in [
            (libc::O_TRUNC, libc::O_TRUNC),
            (libc::O_CREAT, libc::O_CREAT),
            (tmp | libc::O_WRONLY, libc::O_WRONLY),
            (tmp | libc::O_RDWR, libc::O_RDWR),
        ] {
            filter
                .add_rule_conditional(
                    DENY,
                    syscall(name)?,
                    &[ScmpArgCompare::new(
                        arg,
                        MaskedEqual(mask as u64),
                        value as u64,
                    )],
                )
                .map_err(|_| "writer flags")?;
        }
    }
    filter.load().map_err(|_| "writer filter load")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsynchronized_filters_fail_closed() {
        // A sibling thread with its own filter tree makes TSYNC impossible.
        let (ready, rx) = std::sync::mpsc::sync_channel(0);
        let (stop, done) = std::sync::mpsc::sync_channel(0);
        let thread = std::thread::spawn(move || {
            let mut filter = ScmpFilterContext::new(ScmpAction::Allow).unwrap();
            filter.add_rule(DENY, syscall("socket").unwrap()).unwrap();
            filter.load().unwrap();
            ready.send(()).unwrap();
            let _ = done.recv();
        });
        rx.recv().unwrap();
        let result = seal();
        stop.send(()).unwrap();
        thread.join().unwrap();
        assert_eq!(result, Err("seccomp load"));
    }

    #[test]
    fn directories_and_symlinks_are_not_models() {
        assert!(pin(std::path::Path::new("/tmp")).is_err());
        assert!(pin(std::path::Path::new("/proc/self/exe")).is_err());
    }
}

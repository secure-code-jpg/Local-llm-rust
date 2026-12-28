//! The only unsafe boundary. Called once at executable entry before any threads
//! or owned non-stdio descriptors exist. Exit silently on failure so the kernel closes suspicious descriptors.
use std::io;
use std::os::fd::{FromRawFd, OwnedFd};

/// Prevent unrelated descriptors inherited by the single-threaded host
/// launcher from reaching an exec. The launcher then enables only the
/// pins for the next bubblewrap invocation. Every child still checks its fds.
pub fn isolate_descriptors() -> io::Result<()> {
    // SAFETY: Linux close_range takes only scalar arguments. CLOEXEC marks
    // descriptors for a future exec, never closes a live Rust-owned handle,
    // and leaves the three standard streams untouched.
    if unsafe { libc::close_range(3, u32::MAX, libc::CLOSE_RANGE_CLOEXEC as i32) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(super) fn start() -> io::Result<()> {
    // /proc/self/fd lists the directory iterator itself. There can be
    // at most three other entries. After dropping the iterator, require
    // each of 0, 1 and 2 below, so no other descriptor can be present.
    for (index, entry) in std::fs::read_dir("/proc/self/fd")?.enumerate() {
        entry?;
        if index >= 4 {
            return Err(io::Error::other("unexpected inherited descriptor"));
        }
    }
    for fd in 0..=2 {
        // SAFETY: fstat initializes the local buffer on success only.
        let mut st = std::mem::MaybeUninit::uninit();
        if unsafe { libc::fstat(fd, st.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: successful fstat above, no pointers retained.
        if unsafe { st.assume_init() }.st_mode & libc::S_IFMT == libc::S_IFSOCK {
            return Err(io::Error::other("socket in standard streams"));
        }
    }
    // SAFETY: prctl uses only scalar arguments for this operation.
    if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(super) fn socket_denied(family: i32, kind: i32) -> bool {
    // SAFETY: no pointers. Wrap a surprising success immediately for cleanup.
    let raw = unsafe { libc::socket(family, kind | libc::SOCK_CLOEXEC, 0) };
    if raw < 0 {
        return io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
    }
    // SAFETY: socket returned a fresh owned descriptor.
    drop(unsafe { OwnedFd::from_raw_fd(raw) });
    false
}

pub(super) fn alternate_io_denied() -> bool {
    // SAFETY: invalid count and null buffer. No ring can be created. Require
    // EPERM from the filter rather than the argument error from the syscall.
    (unsafe { libc::syscall(libc::SYS_io_uring_setup, 0u32, std::ptr::null::<u8>()) < 0 })
        && io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

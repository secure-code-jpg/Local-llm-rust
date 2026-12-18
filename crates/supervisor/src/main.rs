#[cfg(not(feature = "proof"))]
mod cpu;
mod portal;
#[cfg(feature = "proof")]
mod proof;
use portal::Portal;
use sandbox::{Result, Role};
#[cfg(feature = "proof")]
use std::fs::File;
use std::{env, process::ExitCode};

fn run() -> Result<()> {
    sandbox::enter(Role::Bootstrap)?;
    if env::var_os("WAYLAND_DISPLAY").is_none_or(|v| v.is_empty()) {
        return Err("Local LLM requires a Wayland session.");
    }
    sandbox::context(Role::Bootstrap)?;
    #[cfg(feature = "proof")]
    eprintln!("Outer profile passed");
    #[cfg(not(feature = "proof"))]
    let mut store =
        storage::Store::open().map_err(|_| "app already running or private storage unavailable")?;
    #[cfg(feature = "proof")]
    let directory = env::var_os("XDG_DATA_HOME").ok_or("app storage unavailable")?;
    #[cfg(feature = "proof")]
    let lock = File::open(directory).map_err(|_| "cannot access app directory")?;
    #[cfg(feature = "proof")]
    lock.try_lock().map_err(|_| "app already running")?;
    #[cfg(feature = "proof")]
    let (test, thread) = proof::before_seal();
    let portal = Portal::connect()?;
    #[cfg(feature = "proof")]
    {
        test.send(()).map_err(|_| "seal thread")?;
        thread.join().map_err(|_| "seal probe panicked")??;
    }
    #[cfg(feature = "proof")]
    return proof::run(&portal);
    #[cfg(not(feature = "proof"))]
    {
        let (input, to_ui) = std::io::pipe().map_err(|_| "UI pipe")?;
        let (from_ui, output) = std::io::pipe().map_err(|_| "UI pipe")?;
        let pid = portal.spawn(Role::Ui, input, output, None)?;
        cpu::serve(&portal, store.parts().0, from_ui, to_ui)?;
        if portal.wait(pid)? != 0 {
            return Err("isolated window failed");
        }
        Ok(())
    }
}

fn main() -> ExitCode {
    #[cfg(feature = "proof")]
    if let Some(role) = proof::child_role() {
        return proof::worker_main(role);
    }
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            eprintln!("{reason}");
            ExitCode::FAILURE
        }
    }
}

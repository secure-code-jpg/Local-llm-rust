#[cfg(not(feature = "proof"))]
mod downloads;
mod portal;
#[cfg(feature = "proof")]
mod proof;
use portal::Portal;
use sandbox::{Result, Role};
use std::{env, process::ExitCode};

fn run() -> Result<()> {
    sandbox::enter(Role::Bootstrap)?;
    if env::var_os("WAYLAND_DISPLAY").is_none_or(|v| v.is_empty()) {
        return Err("Local LLM requires a Wayland session.");
    }
    sandbox::context(Role::Bootstrap)?;
    #[cfg(feature = "proof")]
    eprintln!("Outer profile passed");
    #[cfg(feature = "proof")]
    let (test, thread) = proof::before_seal();
    let portal = Portal::connect()?;
    let store =
        storage::Store::open().map_err(|_| "private storage unavailable or app already running")?;
    #[cfg(feature = "proof")]
    {
        test.send(()).map_err(|_| "seal thread")?;
        thread.join().map_err(|_| "seal probe panicked")??;
    }
    #[cfg(feature = "proof")]
    return proof::run(&portal, store);
    #[cfg(not(feature = "proof"))]
    downloads::run(&portal, store)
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

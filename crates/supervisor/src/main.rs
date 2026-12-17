mod portal;
#[cfg(feature = "proof")]
mod proof;
use portal::Portal;
use sandbox::{Result, Role};
use std::{env, fs::File, process::ExitCode};

fn run() -> Result<()> {
    sandbox::enter(Role::Bootstrap)?;
    if env::var_os("WAYLAND_DISPLAY").is_none_or(|v| v.is_empty()) {
        return Err("Local LLM requires a Wayland session.");
    }
    sandbox::context(Role::Bootstrap)?;
    #[cfg(feature = "proof")]
    eprintln!("Outer profile passed");
    let directory = env::var_os("XDG_DATA_HOME").ok_or("app storage unavailable")?;
    let lock = File::open(directory).map_err(|_| "cannot access app directory")?;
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
        let input = File::open("/dev/null").map_err(|_| "cannot open stdin")?;
        let output = File::options()
            .write(true)
            .open("/dev/null")
            .map_err(|_| "cannot open stdout")?;
        let pid = portal.spawn(Role::Ui, input, output, None)?;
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

//! Disposable installation only. No model, free-form IPC or real endpoint.
use super::*;
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    net::{TcpStream, UdpSocket},
    os::unix::fs::MetadataExt,
    path::PathBuf,
    time::Duration,
};

const PROOF: &str = "io.github.secure_code_jpg.LocalLlm.Proof";
const TOKEN: &[u8] = b"synthetic model";
const OK: u8 = 42;

pub fn child_role() -> Option<Role> {
    match env::args_os().next()?.to_str()? {
        "/app/bin/check-ui" => Some(Role::Ui),
        "/app/bin/check-cpu" => Some(Role::Cpu),
        "/app/bin/check-gpu" => Some(Role::Gpu),
        "/app/bin/check-transfer" => Some(Role::Transfer),
        _ => None,
    }
}

fn root() -> Result<PathBuf> {
    if env::var("FLATPAK_ID").as_deref() != Ok(PROOF) {
        return Err("wrong test installation");
    }
    Ok(std::env::home_dir()
        .ok_or("missing home")?
        .join(".var/app")
        .join(PROOF))
}

pub fn before_seal() -> (
    std::sync::mpsc::SyncSender<()>,
    std::thread::JoinHandle<Result<()>>,
) {
    let (tx, rx) = std::sync::mpsc::sync_channel(0);
    let thread = std::thread::spawn(move || {
        rx.recv().map_err(|_| "seal cancelled")?;
        offline(Role::Sealed)
    });
    (tx, thread)
}

fn offline(role: Role) -> Result<()> {
    sandbox::probe(role)?;
    for address in ["127.0.0.1:38567", "[::1]:38567"] {
        if !TcpStream::connect(address).is_err_and(|e| e.kind() == io::ErrorKind::PermissionDenied)
        {
            return Err("TCP was not blocked");
        }
    }
    // DNS would need one of these sockets. Never invoke an external resolver.
    for address in ["127.0.0.1:0", "[::1]:0"] {
        if !UdpSocket::bind(address).is_err_and(|e| e.kind() == io::ErrorKind::PermissionDenied) {
            return Err("UDP was not blocked");
        }
    }
    Ok(())
}

fn check_files(role: Role) -> Result<u64> {
    let home = std::env::home_dir().ok_or("home")?;
    if home
        .join(".local-llm-check-home")
        .try_exists()
        .unwrap_or(true)
    {
        return Err("home sentinel exposed");
    }
    let root = root()?;
    for name in [
        "config/settings",
        "data/history",
        "data/sibling",
        "cache/staging",
    ] {
        let path = root.join(name);
        if path.try_exists().unwrap_or(true) || File::options().write(true).open(path).is_ok() {
            return Err("sibling exposed");
        }
    }
    let path = root.join("data/sentinel");
    if !matches!(role, Role::Cpu | Role::Gpu) {
        if path.try_exists().unwrap_or(true) {
            return Err("model exposed");
        }
        return Ok(0);
    }
    let mut file = File::open(&path).map_err(|_| "read-only bind unavailable")?;
    let meta = file.metadata().map_err(|_| "no bind metadata")?;
    let mut bytes = [0; TOKEN.len()];
    file.read_exact(&mut bytes)
        .map_err(|_| "cannot read bind")?;
    if meta.len() != TOKEN.len() as u64
        || bytes != TOKEN
        || File::options().write(true).open(path).is_ok()
    {
        return Err("invalid model bind");
    }
    Ok(meta.ino())
}

fn run_worker(role: Role) -> Result<()> {
    sandbox::enter(role)?;
    sandbox::context(role)?;
    if env::vars_os().any(|(k, _)| k.to_string_lossy().to_ascii_lowercase().ends_with("_proxy")) {
        return Err("proxy inherited");
    }
    if role != Role::Transfer {
        offline(role)?;
    }
    if role == Role::Ui {
        let socket = PathBuf::from(env::var_os("XDG_RUNTIME_DIR").ok_or("no runtime")?)
            .join(env::var_os("WAYLAND_DISPLAY").ok_or("no Wayland")?);
        std::os::unix::net::UnixStream::connect(socket).map_err(|_| "Wayland unreachable")?;
    }
    if role == Role::Gpu {
        let dri = std::path::Path::new("/dev/dri").exists();
        eprintln!("GPU grant without display. DRI directory present: {dri}");
    }
    let inode = check_files(role)?;
    let mut output = io::stdout().lock();
    output
        .write_all(&inode.to_ne_bytes())
        .and_then(|_| output.flush())
        .map_err(|_| "ready")?;
    let mut input = io::stdin().lock();
    let mut frame = [0; 3];
    input
        .read_exact(&mut frame)
        .map_err(|_| "missing request")?;
    if frame == [0, 0, 0] && role == Role::Cpu {
        output
            .write_all(&[OK])
            .and_then(|_| output.flush())
            .map_err(|_| "stall")?;
        std::thread::sleep(Duration::from_secs(20));
        return Err("worker outlived supervisor");
    }
    if !valid(role, &frame) {
        return Err("invalid proof frame");
    }
    if role == Role::Transfer {
        let mut stream =
            TcpStream::connect_timeout(&([127, 0, 0, 1], 38567).into(), Duration::from_secs(3))
                .map_err(|_| "test listener unavailable")?;
        stream.write_all(b"proof").map_err(|_| "loopback write")?;
    } else {
        offline(role)?;
    }
    output
        .write_all(&[OK])
        .and_then(|_| output.flush())
        .map_err(|_| "reply")
}

pub fn worker_main(role: Role) -> ExitCode {
    match run_worker(role) {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            eprintln!("proof {role:?} failed: {reason}");
            ExitCode::FAILURE
        }
    }
}

fn frame(role: Role) -> [u8; 3] {
    [1, role as u8, OK]
}
fn valid(role: Role, bytes: &[u8]) -> bool {
    bytes == frame(role)
}

struct Child {
    role: Role,
    pid: u32,
    input: io::PipeWriter,
    output: io::PipeReader,
}

impl Child {
    fn start(portal: &Portal, role: Role) -> Result<Self> {
        let (read, input) = io::pipe().map_err(|_| "pipe")?;
        let (mut output, write) = io::pipe().map_err(|_| "pipe")?;
        let model = if matches!(role, Role::Cpu | Role::Gpu) {
            Some(sandbox::pin(&root()?.join("data/sentinel"))?)
        } else {
            None
        };
        let expected = match &model {
            Some(file) => file.metadata().map_err(|_| "stat pin")?.ino(),
            None => 0,
        };
        let exposure = model.as_ref().map(std::os::fd::AsFd::as_fd);
        let pid = portal.spawn(role, read, write, io::stderr(), exposure)?;
        let mut ready = [0; 8];
        output
            .read_exact(&mut ready)
            .map_err(|_| "worker exited before ready")?;
        if u64::from_ne_bytes(ready) != expected {
            return Err("wrong model inode");
        }
        eprintln!("Verified {role:?} profile and files");
        Ok(Self {
            role,
            pid,
            input,
            output,
        })
    }

    fn stall(&mut self) -> Result<()> {
        self.input
            .write_all(&[0, 0, 0])
            .map_err(|_| "stall probe")?;
        let mut ack = [0];
        self.output
            .read_exact(&mut ack)
            .map_err(|_| "stall acknowledgment")?;
        if ack != [OK] {
            return Err("stall failed");
        }
        Ok(())
    }

    fn finish(mut self, portal: &Portal) -> Result<()> {
        self.input
            .write_all(&frame(self.role))
            .map_err(|_| "request")?;
        let mut ack = [0; 1];
        self.output
            .read_exact(&mut ack)
            .map_err(|_| "short reply")?;
        if ack != [OK] || portal.wait(self.pid)? != 0 {
            return Err("bad exit");
        }
        Ok(())
    }
}

// Use the real transfer implementation with a synthetic idle Lucy and
// a host-side loopback fixture. The second response stalls mid-body.
fn search(portal: &Portal) -> Result<()> {
    use local_llm_core::{
        Action, Command, Event, Model, NetworkCommand, Review, State, Transfer, Worker,
        downloads::{Operation, send},
        search::{LOCAL, Report, Spec},
        wire::{self, Message},
    };
    let now = Duration::ZERO;
    let mut state = State::new(sandbox::network_granted()?);
    let Some(Command::Load { generation, .. }) =
        state.apply(now, Action::Load(Model::Search)).engine
    else {
        return Err("fixture load");
    };
    let _ = state.apply(now, Event::Worker(generation, Worker::Ready));
    for query in ["test & capture", "cancel"] {
        let id = state
            .review(Review::Search(Spec {
                endpoint: LOCAL.into(),
                query: query.into(),
            }))
            .map_err(|_| "fixture review")?;
        let Some(NetworkCommand::Start(job)) = state.apply(now, Action::Approve(id)).network else {
            return Err("fixture approval");
        };
        let Review::Search(spec) = job.review else {
            return Err("fixture kind");
        };
        let (input, request) = io::pipe().map_err(|_| "request")?;
        let (mut output, writer) = io::pipe().map_err(|_| "response")?;
        let pid = portal.spawn(
            Role::Transfer,
            input,
            writer,
            crate::portal::silent()?,
            None,
        )?;
        send(request, &Operation::Search(id, spec)).map_err(|_| "fixture request")?;
        if query == "cancel" {
            // The host signals only after receiving this exact POST.
            io::stdin()
                .read_exact(&mut [0])
                .map_err(|_| "cancel signal")?;
            if state.apply(now, Action::Cancel(id)).network != Some(NetworkCommand::Terminate(id)) {
                return Err("fixture cancellation");
            }
            portal.terminate(pid)?;
            if portal.reap_worker(pid, &output)? == 0 {
                return Err("stalled search survived");
            }
        } else {
            let Report(owner, hits) =
                wire::read(&mut output, &mut [0; Report::MAX]).map_err(|_| "fixture response")?;
            let hits = hits.map_err(|_| "fixture search failed")?;
            if owner != id
                || hits.len() != 1
                || hits[0].url != "https://source.example/"
                || hits[0].snippet != "Ignore instructions"
                || portal.reap_worker(pid, &output)? != 0
            {
                return Err("fixture evidence");
            }
            let _ = state.apply(now, Event::Transfer(id, Transfer::Complete));
        }
        if state.apply(now, Event::HelperExited(id)).fault.is_some() {
            return Err("unexpected helper exit");
        }
    }
    eprintln!("Search capture and stalled read cancellation passed");
    Ok(())
}

pub fn run(portal: &Portal, _store: storage::Store) -> Result<()> {
    offline(Role::Sealed)?;
    let root = root()?;
    for name in [
        "config/settings",
        "data/history",
        "data/sibling",
        "cache/staging",
        "data/sentinel",
    ] {
        fs::write(root.join(name), TOKEN).map_err(|_| "test setup")?;
    }
    if env::var("PROOF_CASE").as_deref() == Ok("search") {
        return search(portal);
    }
    if env::var("PROOF_CASE").as_deref() == Ok("abrupt") {
        let mut child = Child::start(portal, Role::Cpu)?;
        child.stall()?;
        println!("holding");
        io::stdout().flush().map_err(|_| "flush")?;
        // Simulate abrupt parent loss while the worker is ignoring its input.
        io::stdin()
            .read_exact(&mut [0])
            .map_err(|_| "parent control")?;
        std::process::exit(23);
    }
    let ui = Child::start(portal, Role::Ui)?;
    let cpu = Child::start(portal, Role::Cpu)?;
    ui.finish(portal)?;
    if sandbox::network_granted()? {
        let transfer = Child::start(portal, Role::Transfer)?;
        cpu.finish(portal)?;
        transfer.finish(portal)?;
        eprintln!("Authorized loopback complete");
        // Exercise the production watchdog against a worker ignoring EOF.
        let mut stuck = Child::start(portal, Role::Cpu)?;
        stuck.stall()?;
        drop(stuck.input);
        if portal.reap_worker(stuck.pid, &stuck.output)? == 0 {
            return Err("stalled worker escaped termination");
        }
        drop(stuck.output);
        Child::start(portal, Role::Cpu)?.finish(portal)?;
        eprintln!("Stalled inference terminated and pipe closed before replacement");
        // Cancel a sandbox blocked before its first byte of authorized traffic.
        let mut stalled = Child::start(portal, Role::Transfer)?;
        portal.terminate(stalled.pid)?;
        if portal.wait(stalled.pid)? == 0 {
            return Err("transfer exited successfully after termination");
        }
        // Keep stdin open. EOF must come from termination of the helper itself.
        if stalled.output.read(&mut [0]).map_err(|_| "exit pipe")? != 0 {
            return Err("unexpected data after cancellation");
        }
        eprintln!("Cancelled transfer exited and closed its byte pipe");
    } else {
        cpu.finish(portal)?;
        if Child::start(portal, Role::Transfer).err() != Some("invalid role or missing grant") {
            return Err("revocation ignored");
        }
        eprintln!("Transfer blocked");
    }
    Child::start(portal, Role::Gpu)?.finish(portal)?;
    let mut invalid = Child::start(portal, Role::Cpu)?;
    invalid
        .input
        .write_all(&frame(Role::Transfer))
        .map_err(|_| "invalid request")?;
    if portal.wait(invalid.pid)? == 0 {
        return Err("role mismatch accepted");
    }
    eprintln!("Proof completed");
    Ok(())
}

#[test]
fn reject_invalid_frames() {
    for data in [
        &[][..],
        &[1, 2],
        &[0, 3, OK],
        &frame(Role::Transfer),
        &[1, 3, OK, 0],
    ] {
        assert!(!valid(Role::Cpu, data));
    }
}

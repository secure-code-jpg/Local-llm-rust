//! Host launcher only. No native model libraries, prompts or model output here.
#![forbid(unsafe_code)]
mod agent;
mod client;

use local_llm_core::Model;
use rustix::{
    fs::OFlags,
    io::{FdFlags, fcntl_setfd},
    process::geteuid,
};
use serde::Deserialize;
use std::{
    env,
    fs::{self, File},
    io::{self, Read},
    os::{
        fd::AsRawFd,
        unix::fs::{FileTypeExt, MetadataExt},
    },
    path::{Path, PathBuf},
    process::{Child, Command, ExitCode, Stdio},
};

const APP: &str = "io.github.secure_code_jpg.LocalLlm";
const DEVICE: &str = "/dev/accel/accel0";
const PIN: OFlags = OFlags::PATH.union(OFlags::CLOEXEC);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    input: PathBuf,
    results: PathBuf,
    instruction: String,
}

fn ensure(ok: bool, why: &'static str) -> io::Result<()> {
    if ok {
        Ok(())
    } else {
        Err(io::Error::other(why))
    }
}

fn policy(file: &File) -> io::Result<Policy> {
    let meta = file.metadata()?;
    ensure(
        meta.is_file()
            && meta.uid() == geteuid().as_raw()
            && meta.nlink() == 1
            && meta.mode() & 0o7777 == 0o600
            && meta.len() <= 4096,
        "agent.json must be a private 0600 file (up to 4 KiB)",
    )?;
    let p: Policy = serde_json::from_reader(file.take(4097))
        .map_err(|_| io::Error::other("invalid agent.json"))?;
    ensure(
        !p.instruction.trim().is_empty()
            && p.instruction.len() <= 256
            && agent::safe(&p.instruction),
        "use a plain text instruction of 1–256 bytes",
    )?;
    Ok(p)
}

fn scopes(home: &Path) -> io::Result<[File; 3]> {
    let policy_file = storage::open_storage(
        &home.join(".config/local-llm-npu/agent.json"),
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC,
    )
    .map_err(|_| io::Error::other("cannot open ~/.config/local-llm-npu/agent.json"))?;
    let p = policy(&policy_file)?;
    let open = |path: &Path| -> io::Result<File> {
        ensure(
            path.strip_prefix(home).is_ok_and(|rel| {
                !rel.as_os_str().is_empty()
                    && rel
                        .iter()
                        .all(|part| !part.as_encoded_bytes().starts_with(b"."))
            }),
            "choose visible, absolute paths below your home directory",
        )?;
        storage::open_storage(path, PIN)
    };
    ensure(
        !p.input.starts_with(&p.results) && !p.results.starts_with(&p.input),
        "use separate input and output paths",
    )?;
    let input = open(&p.input)?;
    let results = open(&p.results)?;
    let a = input.metadata()?;
    let b = results.metadata()?;
    ensure(
        a.uid() == geteuid().as_raw()
            && a.mode() & 0o022 == 0
            && (a.is_dir() || (a.is_file() && a.nlink() == 1 && agent::eligible(&p.input))),
        "choose an owned input folder or a single .txt or .md file",
    )?;
    ensure(
        b.uid() == geteuid().as_raw()
            && b.is_dir()
            && b.mode() & 0o7777 == 0o700
            && (a.dev(), a.ino()) != (b.dev(), b.ino()),
        "choose a separate private 0700 results folder",
    )?;
    Ok([input, results, policy_file])
}

fn isolated() -> Command {
    let mut c = Command::new("/usr/bin/bwrap");
    c.env_clear().args([
        "--unshare-all",
        "--unshare-user",
        "--disable-userns",
        "--new-session",
        "--die-with-parent",
        "--cap-drop",
        "ALL",
        "--clearenv",
        "--ro-bind",
        "/usr/lib",
        "/usr/lib",
        "--ro-bind-try",
        "/usr/lib64",
        "/usr/lib64",
        "--symlink",
        "usr/lib",
        "/lib",
        "--symlink",
        "usr/lib64",
        "/lib64",
        "--ro-bind-try",
        "/etc/ld.so.cache",
        "/etc/ld.so.cache",
        "--proc",
        "/proc",
        "--dev",
        "/dev",
        "--tmpfs",
        "/tmp",
        "--chdir",
        "/",
        "--setenv",
        "LANG",
        "C.UTF-8",
    ]);
    c
}

// The launcher is single-threaded. Make only this child's pins inheritable,
// then close them before spawning another process. Bubblewrap consumes each fd.
fn spawn<const N: usize>(mut c: Command, pins: [File; N]) -> io::Result<Child> {
    sandbox::isolate_descriptors()?;
    for file in &pins {
        fcntl_setfd(file, FdFlags::empty())?;
    }
    c.spawn()
}

fn bind(c: &mut Command, file: &File, dest: &str, write: bool) {
    c.arg(if write { "--bind-fd" } else { "--ro-bind-fd" })
        .arg(file.as_raw_fd().to_string())
        .arg(dest);
}

fn writer(exe: &Path, pins: &[File; 3], watch: bool) -> Command {
    let mut c = isolated();
    // The parent may log to a journal socket. The child must only see pipes.
    c.stderr(Stdio::piped());
    c.arg("--ro-bind").arg(exe).arg("/broker");
    bind(&mut c, &pins[0], "/input", false);
    bind(&mut c, &pins[1], "/results", true);
    bind(&mut c, &pins[2], "/policy", false);
    c.args([
        "--remount-ro",
        "/",
        "--",
        "/broker",
        if watch { "__watch" } else { "__once" },
    ]);
    c
}

fn worker(engine: &Path, weights: Option<&File>, model: Model) -> Command {
    let mut c = isolated();
    c.arg("--ro-bind").arg(engine).arg("/engine");
    if let Some(file) = weights {
        bind(&mut c, file, "/weights.gguf", false);
    }
    c.args(["--dev-bind", DEVICE, DEVICE]);
    for sys in [
        "/sys/class/accel",
        "/sys/dev/char",
        "/sys/devices",
        "/sys/bus/pci",
        "/sys/fs/cgroup",
    ] {
        c.args(["--ro-bind-try", sys, sys]);
    }
    c.args([
        "--setenv",
        // OpenVINO consults HOME during plugin discovery. There is no host
        // password database or real home directory in this namespace.
        "HOME",
        "/tmp",
        "--setenv",
        "GGML_OPENVINO_DEVICE",
        "NPU",
        "--setenv",
        "OMP_WAIT_POLICY",
        "PASSIVE",
        "--setenv",
        "OMP_NUM_THREADS",
        "2",
        "--setenv",
        "LD_LIBRARY_PATH",
        "/engine",
        "--remount-ro",
        "/",
        "--",
        "/engine/local-llm-npu-worker",
        if weights.is_none() {
            "check"
        } else if model == Model::Fast {
            "fast"
        } else {
            "medium"
        },
    ]);
    c.stderr(Stdio::null());
    c
}

fn ui() -> io::Result<Command> {
    let display =
        env::var("WAYLAND_DISPLAY").map_err(|_| io::Error::other("Wayland session required"))?;
    ensure(
        sandbox::valid_display(&display),
        "invalid Wayland socket name",
    )?;
    let mut c = Command::new("/usr/bin/flatpak");
    c.args([
        "run",
        "--user",
        "--sandbox",
        "--socket=wayland",
        "--device=dri",
        "--unshare=network",
        "--clear-env",
        "--unset-env=DBUS_SESSION_BUS_ADDRESS",
        "--unset-env=DBUS_SYSTEM_BUS_ADDRESS",
        "--unset-env=LD_PRELOAD",
        "--unset-env=DISPLAY",
    ])
    .arg(format!("--env=WAYLAND_DISPLAY={display}"))
    .args(["--command=local-llm-ui", APP])
    .stderr(Stdio::piped());
    Ok(c)
}

fn run() -> io::Result<()> {
    use rustix::process::{Resource, Rlimit, setrlimit};
    setrlimit(
        Resource::Core,
        Rlimit {
            current: Some(0),
            maximum: Some(0),
        },
    )?;
    let mut args = env::args_os().skip(1);
    let mode = args.next();
    let preset = args.next();
    let (agent, model) = match (
        mode.as_deref().and_then(|s| s.to_str()),
        preset.as_deref().and_then(|s| s.to_str()),
    ) {
        (Some("__watch" | "__once"), None) => {
            return agent::run(mode.as_deref() == Some("__watch".as_ref()));
        }
        (Some("check"), None) | (Some("chat"), None | Some("fast")) => (None, Model::Fast),
        (Some("chat"), Some("medium")) => (None, Model::Medium),
        (Some("watch"), None) => (Some(true), Model::Fast),
        (Some("once"), None) => (Some(false), Model::Fast),
        _ => {
            return Err(io::Error::other(
                "usage: local-llm-npu check | chat [fast|medium] | once | watch",
            ));
        }
    };
    ensure(args.next().is_none(), "unexpected argument")?;
    let home = PathBuf::from(env::var_os("HOME").ok_or_else(|| io::Error::other("no HOME"))?);
    let exe = env::current_exe()?;
    let engine = exe.with_file_name("engine");
    let scoped = agent.map(|_| scopes(&home)).transpose()?;
    ensure(
        fs::symlink_metadata(DEVICE).is_ok_and(|m| m.file_type().is_char_device())
            && fs::read_to_string("/sys/class/accel/accel0/device/vendor")
                .is_ok_and(|v| v.trim() == "0x8086"),
        "no Intel NPU at /dev/accel/accel0. Check the Linux ivpu driver and firmware",
    )?;
    File::options()
        .read(true)
        .write(true)
        .open(DEVICE)
        .map_err(|_| io::Error::other("permission denied opening the Intel NPU"))?;
    if mode.as_deref() == Some("check".as_ref()) {
        let mut probe = worker(&engine, None, model);
        probe.stdin(Stdio::null()).stdout(Stdio::null());
        let status = spawn(probe, [])?.wait()?;
        ensure(
            status.success(),
            "NPU discovery failed. Check bubblewrap user namespaces, Level Zero and Intel NPU drivers",
        )?;
        eprintln!("OpenVINO selected the Intel NPU inside the offline sandbox.");
        return Ok(());
    }
    let item = storage::artifact(model);
    let weights = storage::open_storage(
        &home
            .join(".var/app")
            .join(APP)
            .join("data/models")
            .join(item.filename),
        PIN,
    )
    .map_err(|_| io::Error::other("download the selected preset in the normal Flatpak first"))?;
    let meta = weights.metadata()?;
    ensure(
        meta.is_file()
            && meta.nlink() == 1
            && meta.uid() == geteuid().as_raw()
            && meta.mode() & 0o7777 == 0o400
            && meta.len() == item.bytes,
        "invalid installed model",
    )?;
    ensure(
        engine.join("local-llm-npu-worker").is_file(),
        "install the matching engine directory",
    )?;
    let (requests, send) = io::pipe()?;
    let (responses, reply) = io::pipe()?;
    let mut backend = worker(&engine, Some(&weights), model);
    backend.stdin(requests).stdout(reply);
    let mut front = match (&scoped, agent) {
        (Some(pins), Some(watch)) => writer(&exe, pins, watch),
        _ => ui()?,
    };
    let mut worker = spawn(backend, [weights])?;
    front.stdin(responses).stdout(send);
    let child = match scoped {
        Some(pins) => spawn(front, pins),
        None => spawn(front, []),
    };
    let result = child.and_then(|mut child| {
        if let Some(mut errors) = child.stderr.take() {
            io::copy(&mut errors, &mut io::stderr().lock())?;
        }
        ensure(
            child.wait()?.success(),
            "session stopped. Check bubblewrap, the matching Flatpak and Intel NPU runtime",
        )
    });
    let _ = worker.kill();
    worker.wait()?;
    result
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("Local LLM NPU: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use local_llm_core::{
        Command as Action,
        cpu::{Client, Finish, Notice, Placement, Reply, Timing, send},
        wire,
    };
    use std::os::unix::fs::PermissionsExt;

    // Run against the actual packaged broker, in its own namespaces and filter.
    #[test]
    #[ignore = "needs built helper and unprivileged user namespaces"]
    fn isolated_broker() -> io::Result<()> {
        let exe = env::current_dir()?
            .join("../../target/debug/local-llm-npu")
            .canonicalize()?;
        let root = tempfile::tempdir()?;
        let home = root.path();
        let config = home.join(".config/local-llm-npu");
        let input = home.join("in");
        let output = home.join("out");
        fs::create_dir_all(&config)?;
        fs::create_dir(&input)?;
        fs::create_dir(&output)?;
        fs::set_permissions(&input, fs::Permissions::from_mode(0o700))?;
        fs::set_permissions(&output, fs::Permissions::from_mode(0o700))?;
        let policy = config.join("agent.json");
        fs::write(
            &policy,
            serde_json::json!({"input":input,"results":output,"instruction":"Summarize"})
                .to_string(),
        )?;
        fs::set_permissions(&policy, fs::Permissions::from_mode(0o600))?;
        fs::write(input.join("doc.txt"), "example")?;
        fs::set_permissions(input.join("doc.txt"), fs::Permissions::from_mode(0o600))?;
        fs::write(output.join("keep.txt"), "keep")?;
        let pins = scopes(home)?;
        let mut cmd = writer(&exe, &pins, false);
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = spawn(cmd, pins)?;
        let mut input = child.stdin.take().unwrap();
        let mut out = child.stdout.take().unwrap();
        let mut buf = vec![0; wire::PROMPT];
        let mut request = || -> io::Result<Client> {
            match wire::read(&mut out, &mut buf) {
                Ok(frame) => Ok(frame),
                Err(err) => {
                    let status = child.wait()?;
                    if let Some(errors) = child.stderr.take() {
                        io::copy(&mut errors.take(1024), &mut io::stderr().lock())?;
                    }
                    Err(io::Error::other(format!("broker {status}: {err}")))
                }
            }
        };
        let mut send_frame = |msg: Notice| send(&mut input, &msg, &mut [0; 1024]);
        send_frame(Notice::Npu(Model::Fast))?;
        let Client::Cpu(req) = request()? else {
            panic!()
        };
        let Action::Load { generation, .. } = req.command else {
            panic!()
        };
        send_frame(Notice::Worker(
            generation,
            Reply::Ready(Placement {
                layers: 25,
                gpu_layers: 25,
                context: 2048,
            }),
        ))?;
        let Client::Cpu(req) = request()? else {
            panic!()
        };
        let Action::Run { turn, prompt, .. } = req.command else {
            panic!()
        };
        assert!(prompt.ends_with("example") && !prompt.contains("doc.txt"));
        send_frame(Notice::Worker(
            generation,
            Reply::Text(turn, "../keep.txt".into()),
        ))?;
        send_frame(Notice::Worker(
            generation,
            Reply::Done(turn, Finish::Complete, Timing::default()),
        ))?;
        assert!(child.wait()?.success());
        assert_eq!(fs::read_dir(&output)?.count(), 2);
        assert_eq!(fs::read_to_string(output.join("keep.txt"))?, "keep");
        Ok(())
    }
}

//! Disposable replacement for the window. No model or prompt data in logs.
#![forbid(unsafe_code)]
use local_llm_core::{
    Action, BACKGROUND_IDLE, Command, Event, Id, Model, State, Worker,
    cpu::{Client, Finish, Notice, Reply, Request, send},
    downloads::{Local, Problem, Request as ModelRequest},
    wire,
};
use std::{
    io,
    time::{Duration, Instant},
};

fn command(state: &mut State, request: Action) -> io::Result<Command> {
    state
        .apply(Duration::ZERO, request)
        .engine
        .ok_or_else(|| io::Error::other("missing CPU command"))
}

fn median(mut samples: [Duration; 5]) -> u128 {
    samples.sort_unstable();
    samples[2].as_millis()
}

fn main() -> io::Result<()> {
    sandbox::enter(sandbox::Role::Ui)
        .and_then(|()| sandbox::context(sandbox::Role::Ui))
        .map_err(io::Error::other)?;
    let mut buf = vec![0; wire::CONTROL];
    let mut read = || wire::read::<Notice>(io::stdin().lock(), &mut buf);
    let mut scratch = vec![0; wire::PROMPT + 4];
    let mut write = |command| {
        send(
            &mut io::stdout().lock(),
            &Client::Cpu(Request {
                command,
                vulkan: false,
                history: Vec::new(),
                query: false,
            }),
            &mut scratch,
        )
    };
    let Notice::Inventory(status) = read()? else {
        return Err(io::Error::other("expected inventory"));
    };
    // Only the opt-in fixture installs this executable as the UI. Acquire Fast
    // through the shipped downloader, then exit for a separate offline run.
    if status.permitted {
        assert!(status.files == [Local::Absent; 4]);
        send(
            &mut io::stdout().lock(),
            &Client::Models(ModelRequest::Download {
                revision: status.revision,
                model: Model::Fast,
                offset: 0,
            }),
            &mut scratch,
        )?;
        while let Notice::Inventory(next) = read()? {
            if let Some(reason) = next.problem {
                return Err(io::Error::other(format!(
                    "Fast download failed: {reason:?}"
                )));
            }
            if next.active.is_none() && next.files[0] == Local::Verified {
                eprintln!("Fast downloaded and verified by the installed supervisor");
                return Ok(());
            }
        }
        return Err(io::Error::other("unexpected download reply"));
    }
    assert!(matches!(
        status.files,
        [Local::Present, Local::Absent, Local::Absent, Local::Absent]
    ));
    eprintln!("CPU test received Fast inventory");
    let mut state = State::new(false);
    let now = Duration::ZERO;
    let mut first_load = Duration::ZERO;
    for cycle in 0..10 {
        let start = Instant::now();
        let load = command(&mut state, Action::Load(Model::Fast))?;
        let Command::Load { generation, .. } = load else {
            unreachable!()
        };
        write(load)?;
        assert!(
            matches!(read()?,Notice::Worker(g,Reply::Ready(p)) if g==generation && p.gpu_layers==0 && p.context==2048)
        );
        let _ = state.apply(now, Event::Worker(generation, Worker::Ready));

        if cycle == 0 {
            first_load = start.elapsed();
            eprintln!("Verified Fast loaded in the offline worker");
        }
        if cycle < 9 {
            write(command(&mut state, Action::Unload)?)?;
        } else {
            measure(&mut state, generation, &mut read, &mut write, first_load)?;
            let start = Instant::now();
            send(
                &mut io::stdout().lock(),
                &Client::Background(generation, true),
                &mut [0; 1024],
            )?;
            eprintln!("Fast background idle");
            assert!(matches!(read()?,Notice::IdleExpired(g) if g==generation));
            assert!(start.elapsed() >= BACKGROUND_IDLE);
            // The supervisor already started teardown. Do not send a second shutdown.
            let _ = command(&mut state, Action::Unload)?;
        }
        assert!(matches!(read()?,Notice::Exited(g,None) if g==generation));
        assert!(
            state
                .apply(now, Event::EngineExited(generation))
                .fault
                .is_none()
        );
    }
    eprintln!("Fast ten exits confirmed");
    // The host measures a full idle minute after background eviction.
    std::thread::sleep(Duration::from_secs(65));
    // After teardown the same pipes must handle model controls, still offline.
    send(
        &mut io::stdout().lock(),
        &Client::Models(ModelRequest::Download {
            revision: status.revision,
            model: Model::Fast,
            offset: 0,
        }),
        &mut scratch,
    )?;
    assert!(
        matches!(read()?, Notice::Inventory(next) if next.problem == Some(Problem::Offline)
        && next.active.is_none() && next.files == status.files)
    );
    eprintln!("Offline transfer refused after CPU unload");
    Ok(())
}

fn measure(
    state: &mut State,
    generation: Id,
    mut read: impl FnMut() -> io::Result<Notice>,
    mut write: impl FnMut(Command) -> io::Result<()>,
    first_load: Duration,
) -> io::Result<()> {
    let mut first = [Duration::ZERO; 5];
    let mut stop = first;
    let mut reply = first;
    // One warm-up pair and five identical pairs on the same worker.
    for sample in 0..=5 {
        for cancel in [true, false] {
            let question = if cancel {
                "Write a long list of integers starting at one."
            } else {
                "Reply with one word only. What color is grass?"
            };
            let run = command(
                state,
                Action::Send {
                    model: Model::Fast,
                    prompt: question.into(),
                },
            )?;
            let Command::Run { turn, .. } = run else {
                unreachable!()
            };
            let started = Instant::now();
            write(run)?;
            let mut visible = None;
            loop {
                match read()? {
                    Notice::Worker(g, Reply::Text(t, text)) if (g, t) == (generation, turn) => {
                        if visible.is_none() && !text.trim().is_empty() {
                            visible = Some(Instant::now());
                            if cancel {
                                write(command(state, Action::Stop)?)?;
                            }
                        }
                    }
                    Notice::Worker(g, Reply::Done(t, why)) if (g, t) == (generation, turn) => {
                        let at = visible.ok_or_else(|| io::Error::other("no visible output"))?;
                        assert_eq!(
                            why,
                            if cancel {
                                Finish::Stopped
                            } else {
                                Finish::Complete
                            }
                        );
                        if sample > 0 {
                            if cancel {
                                stop[sample - 1] = at.elapsed();
                            } else {
                                first[sample - 1] = at.duration_since(started);
                                reply[sample - 1] = started.elapsed();
                            }
                        }
                        let _ = state.apply(
                            Duration::ZERO,
                            Event::Worker(g, Worker::Finished { turn: t }),
                        );
                        break;
                    }
                    _ => return Err(io::Error::other("unexpected response")),
                }
            }
        }
    }
    eprintln!("CPU test observed Stop");
    eprintln!(
        "Fast CPU ms load={} first={} stop={} reply={}",
        first_load.as_millis(),
        median(first),
        median(stop),
        median(reply)
    );
    Ok(())
}

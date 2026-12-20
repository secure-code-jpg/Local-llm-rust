//! Disposable replacement for the window. No model or prompt data in logs.
#![forbid(unsafe_code)]
use local_llm_core::{
    Action, Command, Event, Model, State, Worker,
    cpu::{Client, Finish, Notice, Reply, Request, send},
    downloads::{Local, Problem, Request as ModelRequest},
    wire,
};
use std::{io, time::Duration};

fn main() -> io::Result<()> {
    sandbox::enter(sandbox::Role::Ui)
        .and_then(|()| sandbox::context(sandbox::Role::Ui))
        .map_err(io::Error::other)?;
    let mut buf = vec![0; wire::PROMPT + 4];
    let mut read = || wire::read::<Notice>(io::stdin().lock(), &mut buf);
    let mut scratch = vec![0; wire::PROMPT + 4];
    let mut write = |command| {
        send(
            &mut io::stdout().lock(),
            &Client::Cpu(Request {
                command,
                vulkan: false,
                history: Vec::new(),
            }),
            &mut scratch,
        )
    };
    let Notice::Inventory(status) = read()? else {
        return Err(io::Error::other("expected inventory"));
    };
    assert!(!status.permitted);
    assert!(matches!(
        status.files,
        [Local::Present, Local::Absent, Local::Absent, Local::Absent]
    ));
    eprintln!("CPU test received Fast inventory");
    let mut state = State::new(false);
    let now = Duration::ZERO;
    let load = state.apply(now, Action::Load(Model::Fast)).engine.unwrap();
    let Command::Load { generation, .. } = load else {
        unreachable!()
    };
    write(load)?;
    assert!(
        matches!(read()?,Notice::Worker(g,Reply::Ready(p)) if g==generation && p.gpu_layers==0 && p.context==2048)
    );
    let _ = state.apply(now, Event::Worker(generation, Worker::Ready));
    eprintln!("Verified Fast loaded in the offline worker");
    for cancel in [true, false] {
        let question = if cancel {
            "Write a long list of integers starting at one."
        } else {
            "Reply with one word only. What color is grass?"
        };
        let run = state
            .apply(
                now,
                Action::Send {
                    model: Model::Fast,
                    prompt: question.into(),
                },
            )
            .engine
            .unwrap();
        let Command::Run { turn, .. } = run else {
            unreachable!()
        };
        write(run)?;
        let mut visible = false;
        loop {
            match read()? {
                Notice::Worker(g, Reply::Text(t, text)) if (g, t) == (generation, turn) => {
                    if !visible && !text.trim().is_empty() {
                        visible = true;
                        if cancel {
                            write(state.apply(now, Action::Stop).engine.unwrap())?;
                        }
                    }
                }
                Notice::Worker(g, Reply::Done(t, why)) if (g, t) == (generation, turn) => {
                    assert!(visible);
                    assert_eq!(
                        why,
                        if cancel {
                            Finish::Stopped
                        } else {
                            Finish::Complete
                        }
                    );
                    if cancel {
                        eprintln!("CPU test observed Stop");
                    }
                    let _ = state.apply(now, Event::Worker(g, Worker::Finished { turn: t }));
                    break;
                }
                _ => return Err(io::Error::other("unexpected response")),
            }
        }
    }
    write(state.apply(now, Action::Unload).engine.unwrap())?;
    assert!(matches!(read()?,Notice::Exited(g,false) if g==generation));
    eprintln!("Stop, a second reply and confirmed exit passed");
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

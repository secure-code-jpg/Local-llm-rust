//! Opt-in test client for the disposable Flatpak. No text or model data in logs.
#![forbid(unsafe_code)]
use local_llm_core::{
    Action, Command, Event, Model, State, Worker,
    cpu::{Client, Finish, Notice, Reply, Request, send},
    downloads::{Local, Request as ModelRequest},
    search::{BUNDLED, LOCAL, Spec},
    wire,
};
use std::{
    io,
    time::{Duration, Instant},
};

fn main() -> io::Result<()> {
    sandbox::enter(sandbox::Role::Ui)
        .and_then(|()| sandbox::context(sandbox::Role::Ui))
        .map_err(io::Error::other)?;
    let mut buf = vec![0; wire::CONTROL];
    let mut read = || wire::read::<Notice>(io::stdin().lock(), &mut buf);
    let mut scratch = vec![0; wire::PROMPT + 4];
    let mut write = |client| send(&mut io::stdout().lock(), &client, &mut scratch);
    let mut state = State::new(true);
    let now = Duration::ZERO;
    let Notice::Inventory(mut status) = read()? else {
        return Err(io::Error::other("missing inventory"));
    };
    assert!(status.permitted && status.files == [Local::Absent; 4]);
    for model in [Model::Search, Model::Large] {
        if model == Model::Large && option_env!("MODEL_FIXTURE") != Some("true") {
            break;
        }
        let download = Instant::now();
        write(Client::Models(ModelRequest::Download {
            revision: status.revision,
            model,
            offset: 0,
        }))?;
        loop {
            let Notice::Inventory(update) = read()? else {
                return Err(io::Error::other("missing update"));
            };
            if let Some(reason) = update.problem {
                eprintln!("Checked {model:?} download failed {reason:?}");
                return Err(io::Error::other("download failed"));
            }
            if update.active.is_none() {
                assert!(update.files[model as usize] == Local::Verified);
                status = update;
                break;
            }
        }
        eprintln!(
            "Checked {model:?} download ms={}",
            download.elapsed().as_millis()
        );
        let load = Instant::now();
        let Some(Command::Load { generation, .. }) = state.apply(now, Action::Load(model)).engine
        else {
            return Err(io::Error::other("load refused"));
        };
        write(Client::Cpu(Request {
            command: Command::Load { generation, model },
            vulkan: model == Model::Search,
            history: Vec::new(),
        }))?;
        match read()? {
            Notice::Worker(id, Reply::Ready(p)) if id == generation => {
                eprintln!(
                    "Checked {model:?} context={} GPU layers={} load ms={}",
                    p.context,
                    p.gpu_layers,
                    load.elapsed().as_millis()
                );
            }
            Notice::Exited(_, reason) => {
                eprintln!("Checked {model:?} load failed {reason:?}");
                return Err(io::Error::other("load failed"));
            }
            _ => return Err(io::Error::other("missing ready")),
        }
        let _ = state.apply(now, Event::Worker(generation, Worker::Ready));
        if model == Model::Search {
            write(Client::Search(
                generation,
                1,
                Spec {
                    endpoint: LOCAL.into(),
                    query: "test".into(),
                },
            ))?;
            match read()? {
                Notice::Search(1, Ok(hits))
                    if hits.len() == 1 && hits[0].url == "https://source.example/" => {}
                Notice::Search(1, Err(reason)) => {
                    eprintln!("Checked Search request failed {reason:?}");
                    return Err(io::Error::other("search failed"));
                }
                _ => return Err(io::Error::other("missing result")),
            }
            eprintln!("Lucy received one local search result");
            if option_env!("SEARCH_FIXTURE") == Some("true") {
                let started = Instant::now();
                write(Client::Search(
                    generation,
                    2,
                    Spec {
                        endpoint: BUNDLED.into(),
                        query: "rust programming language".into(),
                    },
                ))?;
                match read()? {
                    Notice::Search(2, Ok(hits)) if !hits.is_empty() => {
                        eprintln!(
                            "Lucy received {} bundled results in {} ms",
                            hits.len(),
                            started.elapsed().as_millis()
                        );
                    }
                    Notice::Search(2, Err(reason)) => {
                        eprintln!("Checked Search bundled request failed {reason:?}");
                        return Err(io::Error::other("bundled search failed"));
                    }
                    _ => return Err(io::Error::other("missing bundled results")),
                }
            }
        }
        let Some(command) = state
            .apply(
                now,
                Action::Send {
                    model,
                    prompt: "Reply with the number 4.".into(),
                },
            )
            .engine
        else {
            return Err(io::Error::other("run refused"));
        };
        let mut cpu = |command| {
            write(Client::Cpu(Request {
                command,
                vulkan: false,
                history: Vec::new(),
            }))
        };
        let started = Instant::now();
        cpu(command)?;
        let mut visible = false;
        loop {
            match read()? {
                Notice::Worker(id, Reply::Text(_, text)) if id == generation => {
                    if !visible && !text.trim().is_empty() {
                        visible = true;
                        eprintln!(
                            "Checked {model:?} first text ms={}",
                            started.elapsed().as_millis()
                        );
                        if model == Model::Search
                            && let Some(stop) = state.apply(now, Action::Stop).engine
                        {
                            cpu(stop)?;
                        }
                    }
                }
                Notice::Worker(id, Reply::Done(turn, finish)) if id == generation => {
                    eprintln!(
                        "Checked {model:?} finish {finish:?} ms={}",
                        started.elapsed().as_millis()
                    );
                    if !visible
                        || !(finish == Finish::Complete
                            || (model == Model::Search && finish == Finish::Stopped))
                    {
                        return Err(io::Error::other("incomplete reply"));
                    }
                    let _ = state.apply(now, Event::Worker(generation, Worker::Finished { turn }));
                    break;
                }
                Notice::Exited(_, reason) => {
                    eprintln!(
                        "Checked {model:?} early exit {reason:?} ms={}",
                        started.elapsed().as_millis()
                    );
                    return Err(io::Error::other("worker exit"));
                }
                _ => return Err(io::Error::other("unexpected reply")),
            }
        }
        let Some(unload) = state.apply(now, Action::Unload).engine else {
            return Err(io::Error::other("unload refused"));
        };
        cpu(unload)?;
        assert!(matches!(read()?, Notice::Exited(id, None) if id == generation));
        let _ = state.apply(now, Event::EngineExited(generation));
        eprintln!("Checked {model:?} reply and unload");
    }
    Ok(())
}

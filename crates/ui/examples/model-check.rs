//! Opt-in test client for the disposable Flatpak. No text or model data in logs.
#![forbid(unsafe_code)]
use local_llm_core::{
    Action, Command, Event, Model, State, Worker,
    cpu::{Client, Finish, Notice, Reply, Request, send},
    downloads::{Local, Request as ModelRequest},
    research,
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
            query: false,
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
        let mut prompt = "Reply with the number 4.".to_string();
        let mut source_count = 0;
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
                            "Lucy received {} bundled results and {} pages in {} ms",
                            hits.len(),
                            hits.iter().filter(|h| h.read).count(),
                            started.elapsed().as_millis()
                        );
                    }
                    Notice::Search(2, Err(reason)) => {
                        eprintln!("Checked Search bundled request failed {reason:?}");
                        return Err(io::Error::other("bundled search failed"));
                    }
                    _ => return Err(io::Error::other("missing bundled results")),
                }
                let started = Instant::now();
                let question = "What are today's top world news headlines?";
                let command = state
                    .apply(
                        now,
                        Action::Send {
                            model,
                            prompt: research::plan(question)
                                .ok_or(io::Error::other("planning failed"))?,
                        },
                    )
                    .engine
                    .ok_or(io::Error::other("plan refused"))?;
                write(Client::Cpu(Request {
                    command,
                    vulkan: false,
                    query: true,
                    history: Vec::new(),
                }))?;
                let mut terms = String::new();
                loop {
                    match read()? {
                        Notice::Worker(id, Reply::Text(_, text)) if id == generation => {
                            if terms.len() <= research::QUESTION {
                                terms.push_str(&text);
                            }
                        }
                        Notice::Worker(
                            id,
                            Reply::Done(turn, Finish::Complete | Finish::Limit, _),
                        ) if id == generation => {
                            let _ = state.apply(now, Event::Worker(id, Worker::Finished { turn }));
                            break;
                        }
                        _ => return Err(io::Error::other("planning interrupted")),
                    }
                }
                let spec = research::request(BUNDLED.into(), question, &terms)
                    .ok_or(io::Error::other("no query"))?;
                eprintln!(
                    "Checked Search plan ms={} selected={}",
                    started.elapsed().as_millis(),
                    spec.query.eq_ignore_ascii_case(terms.trim())
                );
                write(Client::Search(generation, 3, spec))?;
                match read()? {
                    Notice::Search(3, Ok(hits)) => {
                        let pages = hits.iter().filter(|hit| hit.read).count();
                        eprintln!(
                            "Lucy received {} headlines and {pages} pages in {} ms",
                            hits.len(),
                            started.elapsed().as_millis()
                        );
                        if pages == 0 || !hits.iter().all(|h| h.title.contains(" UTC ")) {
                            return Err(io::Error::other("no dated page"));
                        }
                        source_count = hits.len();
                        prompt = research::evidence(question, &hits);
                    }
                    Notice::Search(3, Err(reason)) => {
                        eprintln!("Checked Search news request failed {reason:?}");
                        return Err(io::Error::other("news failed"));
                    }
                    _ => return Err(io::Error::other("missing news")),
                }
            }
        }
        let Some(command) = state.apply(now, Action::Send { model, prompt }).engine else {
            return Err(io::Error::other("run refused"));
        };
        let mut cpu = |command| {
            write(Client::Cpu(Request {
                command,
                vulkan: false,
                history: Vec::new(),
                query: false,
            }))
        };
        let started = Instant::now();
        cpu(command)?;
        let mut visible = false;
        let mut answer = String::new();
        loop {
            match read()? {
                Notice::Worker(id, Reply::Text(_, text)) if id == generation => {
                    if source_count > 0 {
                        if answer.len() + text.len() > local_llm_core::cpu::ANSWER {
                            return Err(io::Error::other("answer too long"));
                        }
                        answer.push_str(&text);
                    }
                    if !visible && !text.trim().is_empty() {
                        visible = true;
                        eprintln!(
                            "Checked {model:?} first text ms={}",
                            started.elapsed().as_millis()
                        );
                        if model == Model::Search
                            && source_count == 0
                            && let Some(stop) = state.apply(now, Action::Stop).engine
                        {
                            cpu(stop)?;
                        }
                    }
                }
                Notice::Worker(id, Reply::Done(turn, finish, _)) if id == generation => {
                    eprintln!(
                        "Checked {model:?} finish {finish:?} ms={}",
                        started.elapsed().as_millis()
                    );
                    if source_count > 0 {
                        let cited = research::citations(&answer, source_count)
                            .is_some_and(|a| a.len() > 32);
                        eprintln!("Checked Search cited={cited} bytes={}", answer.len());
                        if !cited {
                            return Err(io::Error::other("no cited answer"));
                        }
                    }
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

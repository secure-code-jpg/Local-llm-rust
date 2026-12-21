use local_llm_core::*;
use std::time::Duration;

fn sec(n: u64) -> Duration {
    Duration::from_secs(n)
}

#[test]
fn l1_duplicate_background_does_not_extend_idle() {
    let mut s = State::default();
    let id = load(&mut s, Model::Large);
    let _ = s.apply(sec(0), Action::Background);
    let timer = s.idle_timer().unwrap();
    assert_eq!(timer.at, sec(120));
    let _ = s.apply(sec(110), Action::Background);
    assert_eq!(s.idle_timer(), Some(timer));
    assert_eq!(
        s.apply(Duration::from_millis(119999), timer),
        Effects::default()
    );
    assert_eq!(s.apply(sec(120), timer).engine, Some(Command::Shutdown(id)));
    assert_eq!(s.apply(sec(121), timer), Effects::default());
}

fn load(s: &mut State, model: Model) -> Id {
    let Some(Command::Load { generation, .. }) = s.apply(sec(0), Action::Load(model)).engine else {
        panic!()
    };
    assert_eq!(
        s.apply(sec(0), Event::Worker(generation, Worker::Ready)),
        Effects::default()
    );
    generation
}

fn send(model: Model) -> Action {
    Action::Send {
        model,
        prompt: "synthetic".into(),
    }
}

fn token(turn: Id) -> Worker<'static> {
    Worker::Token {
        turn,
        text: "data".into(),
    }
}

#[test]
fn l2_switch_waits_for_exit_and_ignores_stale_work() {
    let mut s = State::default();
    let old = load(&mut s, Model::Fast);
    let _ = s.apply(sec(0), Action::Background);
    let first = s.idle_timer().unwrap();
    let _ = s.apply(sec(119), Action::Foreground);
    assert_eq!(s.idle_timer(), None);
    let _ = s.apply(sec(119), Action::Background);
    let second = s.idle_timer().unwrap();
    assert_eq!(second.at, sec(239));
    assert_eq!(s.apply(sec(120), first), Effects::default());
    let Some(Command::Run { turn, .. }) = s.apply(sec(121), send(Model::Fast)).engine else {
        panic!()
    };
    assert_eq!(s.idle_timer(), None);
    assert_eq!(
        s.apply(sec(122), send(Model::Medium)).engine,
        Some(Command::Shutdown(old))
    );
    assert_eq!(s.apply(sec(123), Action::Foreground), Effects::default());
    assert_eq!(
        s.apply(sec(123), Event::Worker(old, token(turn))),
        Effects::default()
    );
    let Some(Command::Load {
        generation,
        model: Model::Medium,
    }) = s.apply(sec(124), Event::EngineExited(old)).engine
    else {
        panic!()
    };
    assert_ne!(old, generation);
    let Some(Command::Run { turn: current, .. }) = s
        .apply(sec(125), Event::Worker(generation, Worker::Ready))
        .engine
    else {
        panic!()
    };
    let _ = s.apply(sec(126), Action::Background);
    assert_eq!(
        s.apply(sec(127), Event::Worker(old, token(current))),
        Effects::default()
    );
    assert_eq!(
        s.apply(sec(128), Event::Worker(generation, token(turn))),
        Effects::default()
    );
    assert_eq!(
        s.apply(sec(129), Event::Worker(generation, token(current)))
            .token
            .as_deref(),
        Some("data")
    );
    let _ = s.apply(
        sec(130),
        Event::Worker(generation, Worker::Finished { turn: current }),
    );
    assert_eq!(s.apply(sec(239), second), Effects::default());
    assert_eq!(s.idle_timer().unwrap().at, sec(250));
}

fn download() -> Review {
    Review::Download {
        model: Model::Fast,
        offset: 10,
    }
}

fn search() -> Review {
    Review::Search(local_llm_core::search::Spec {
        endpoint: local_llm_core::search::LOCAL.into(),
        query: "synthetic".into(),
    })
}

#[test]
fn l3_idle_begins_after_completion_or_stop_ack_even_with_download() {
    for stop in [false, true] {
        let mut s = State::new(true);
        let id = load(&mut s, Model::Search);
        let Some(Command::Run { turn, .. }) = s.apply(sec(0), send(Model::Search)).engine else {
            panic!()
        };
        let _ = s.apply(sec(0), Action::Background);
        assert!(s.idle_timer().is_none());
        if stop {
            assert_eq!(
                s.apply(sec(179), Action::Stop).engine,
                Some(Command::Stop {
                    generation: id,
                    turn
                })
            );
            assert_eq!(
                s.apply(sec(179), Event::Worker(id, token(turn))),
                Effects::default()
            );
            assert!(s.idle_timer().is_none());
        }
        let _ = s.apply(sec(180), Event::Worker(id, Worker::Finished { turn }));
        let timer = s.idle_timer().unwrap();
        assert_eq!(timer.at, sec(300));
        if stop {
            let job = s.review(download()).unwrap();
            assert!(matches!(
                s.apply(sec(190), Action::Approve(job)).network,
                Some(NetworkCommand::Start(_))
            ));
        } else {
            s.review(search()).unwrap();
        }
        assert_eq!(s.apply(sec(300), timer).engine, Some(Command::Shutdown(id)));
        assert_eq!(
            s.apply(sec(301), Event::EngineExited(id)),
            Effects::default()
        );
        assert_eq!(s.apply(sec(302), Action::Foreground), Effects::default());
    }
}

#[test]
fn approvals_are_single_use_and_expire_even_if_completion_wins_the_race() {
    assert!(State::default().review(download()).is_err());
    let mut s = State::new(true);
    let engine = load(&mut s, Model::Search);
    let _ = s.apply(sec(0), Action::Background);
    let edited = s.review(search()).unwrap();
    let current = s.review(search()).unwrap();
    assert_eq!(s.apply(sec(1), Action::Approve(edited)), Effects::default());
    assert_eq!(
        s.apply(sec(1), Action::Approve(current)).network,
        Some(NetworkCommand::Start(Job {
            id: current,
            review: search()
        }))
    );
    assert!(s.idle_timer().is_none());
    let timer = s.transfer_timer().unwrap();
    assert_eq!(timer.at, sec(16));
    assert_eq!(
        s.apply(sec(2), Action::Approve(current)),
        Effects::default()
    );
    assert_eq!(
        s.apply(sec(2), Event::Worker(engine, token(current))),
        Effects::default()
    );
    let late = s.apply(sec(16), Event::Transfer(current, Transfer::Complete));
    assert_eq!(late.fault, Some(Fault::Expired));
    assert_eq!(late.network, Some(NetworkCommand::Terminate(current)));
    assert!(s.review(download()).is_err());
    assert_eq!(s.apply(sec(17), timer), Effects::default());
    let _ = s.apply(sec(17), Event::HelperExited(current));
    assert_eq!(s.idle_timer().unwrap().at, sec(136));
    let second = s.review(search()).unwrap();
    let _ = s.apply(sec(18), Action::Approve(second));
    let timeout = s.transfer_timer().unwrap();
    assert_eq!(
        s.apply(sec(33), timeout).network,
        Some(NetworkCommand::Terminate(second))
    );
}

#[test]
fn lock_delete_and_quit_wait_for_confirmed_exits() {
    let mut s = State::new(true);
    let id = load(&mut s, Model::Fast);
    let revoked = s.review(download()).unwrap();
    let _ = s.apply(sec(0), Action::LockOffline(true));
    let _ = s.apply(sec(0), Action::LockOffline(false));
    assert_eq!(
        s.apply(sec(0), Action::Approve(revoked)),
        Effects::default()
    );
    let job = s.review(download()).unwrap();
    let _ = s.apply(sec(0), Action::Approve(job));
    let delete = s.apply(sec(1), Action::Delete(Model::Fast));
    assert_eq!(delete.engine, Some(Command::Shutdown(id)));
    assert_eq!(delete.network, Some(NetworkCommand::Terminate(job)));
    assert_eq!(delete.delete, None);
    assert_eq!(
        s.apply(sec(2), Event::Transfer(job, Transfer::Complete)),
        Effects::default()
    );
    let _ = s.apply(sec(2), Action::Quit);
    assert_eq!(s.apply(sec(2), Event::EngineExited(id)), Effects::default());
    assert!(!s.closed());
    assert_eq!(
        s.apply(sec(3), Event::HelperExited(job)).delete,
        Some(Model::Fast)
    );
    assert!(s.closed());
    assert_eq!(s.apply(sec(4), send(Model::Fast)), Effects::default());
}

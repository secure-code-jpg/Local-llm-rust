//! A single Linux one-shot alarm. Boot time includes suspend without waking the machine.
use super::Signal;
use rustix::time::{
    ClockId, Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec, clock_gettime,
    timerfd_create, timerfd_settime,
};
use sandbox::Result;
use std::{fs::File, io::Read, sync::mpsc::SyncSender, time::Duration};

pub(super) struct Alarm {
    fd: File,
    deadline: Option<Timespec>,
}

impl Alarm {
    // Created lazily on first background idle. This process-lifetime reader only
    // wakes on expiration. It holds no model or worker descriptors.
    pub fn new(events: SyncSender<Signal>) -> Result<Self> {
        let fd = File::from(
            timerfd_create(TimerfdClockId::Boottime, TimerfdFlags::CLOEXEC)
                .map_err(|_| "idle timer")?,
        );
        let mut reader = fd.try_clone().map_err(|_| "idle reader")?;
        std::thread::Builder::new()
            .spawn(move || {
                while reader.read_exact(&mut [0; 8]).is_ok() {
                    if events.send(Signal::Wake).is_err() {
                        return;
                    }
                }
                let _ = events.send(Signal::Invalid);
            })
            .map_err(|_| "idle thread")?;
        Ok(Self { fd, deadline: None })
    }

    pub fn arm(&mut self, delay: Duration) -> Result<()> {
        if self.deadline.is_none() {
            let at = clock_gettime(ClockId::Boottime)
                .checked_add(delay.try_into().map_err(|_| "idle delay")?)
                .ok_or("idle overflow")?;
            self.set(Some(at))?;
        }
        Ok(())
    }

    pub fn cancel(&mut self) -> Result<()> {
        if self.deadline.is_some() {
            self.set(None)?;
        }
        Ok(())
    }

    fn set(&mut self, deadline: Option<Timespec>) -> Result<()> {
        timerfd_settime(
            &self.fd,
            TimerfdTimerFlags::ABSTIME,
            &Itimerspec {
                it_interval: Timespec::default(),
                it_value: deadline.unwrap_or_default(),
            },
        )
        .map_err(|_| "idle deadline")?;
        self.deadline = deadline;
        Ok(())
    }

    // Wake is only a hint. A queued wake from a previous arm cannot expire
    // a different generation or interrupt a new turn.
    pub fn expired(&self) -> bool {
        self.deadline
            .is_some_and(|at| clock_gettime(ClockId::Boottime) >= at)
    }
}

#[test]
fn cancelled_and_duplicate_deadlines_do_not_extend_residency() {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let mut alarm = Alarm::new(tx).unwrap();
    alarm.arm(Duration::from_secs(120)).unwrap();
    let original = alarm.deadline;
    alarm.arm(Duration::from_secs(240)).unwrap();
    assert_eq!(alarm.deadline, original);
    alarm.cancel().unwrap();
    assert!(!alarm.expired());
    alarm.arm(Duration::from_millis(5)).unwrap();
    assert!(matches!(
        rx.recv_timeout(Duration::from_secs(2)),
        Ok(Signal::Wake)
    ));
    assert!(alarm.expired());
    alarm.cancel().unwrap();
    assert!(!alarm.expired());
}

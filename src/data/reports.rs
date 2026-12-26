// SPDX-License-Identifier: GPL-3.0-only
//! What the server is told about playing (started, how far, stopped), for films and music together, one report after
//! the other: two at the same time could arrive in the wrong order, and a late "playing" after "stopped" leaves the
//! film playing there.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// One report holds the next ones up this long at most.
pub const LIMIT: Duration = Duration::from_secs(15);
/// The app waits this long for its last reports before it ends.
const LAST: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Report {
    Start,
    Progress,
    Stopped,
}

type Job = Pin<Box<dyn Future<Output = ()>>>;

#[derive(Default)]
struct Line {
    waiting: RefCell<VecDeque<(Report, String, Job)>>,
    busy: Cell<bool>,
    /// What isn't waited for by the reports after it: "stopped" that was passed by, and what comes after "stopped".
    beside: Cell<usize>,
}

impl Line {
    /// Sends the report about `id` after the ones before. (Of its places that wait only the newest counts, and none
    /// before "stopped".)
    fn send(self: &Rc<Self>, limit: Duration, kind: Report, id: &str, job: impl Future<Output = ()> + 'static) {
        {
            let mut waiting = self.waiting.borrow_mut();
            if kind != Report::Start {
                waiting.retain(|(k, i, _)| *k != Report::Progress || i != id);
            }
            waiting.push_back((kind, id.to_string(), Box::pin(job)));
        }
        if self.busy.replace(true) {
            return;
        }
        let me = self.clone();
        let here = gtk::glib::MainContext::ref_thread_default();
        let ctx = here.clone();
        here.spawn_local(async move {
            loop {
                let next = me.waiting.borrow_mut().pop_front();
                let Some((kind, _, job)) = next else { break };
                if kind != Report::Stopped {
                    // (Given up in time by themselves: see [in_time].)
                    job.await;
                    continue;
                }
                // "Stopped" is never given up; the next film doesn't wait for it any longer, though.
                let _ = gtk::glib::future_with_timeout(limit, me.beside(&ctx, job)).await;
            }
            me.busy.set(false);
        });
    }

    /// Does `job` now, whatever is in the line. (Not idle until it's done.)
    fn beside(self: &Rc<Self>, ctx: &gtk::glib::MainContext, job: impl Future<Output = ()> + 'static) -> gtk::glib::JoinHandle<()> {
        self.beside.set(self.beside.get() + 1);
        let me = self.clone();
        ctx.spawn_local(async move {
            job.await;
            me.beside.set(me.beside.get() - 1);
        })
    }

    fn idle(&self) -> bool {
        !self.busy.get() && self.beside.get() == 0
    }

    async fn finished(&self, most: Duration) {
        let since = Instant::now();
        while !self.idle() && since.elapsed() < most {
            gtk::glib::timeout_future(Duration::from_millis(50)).await;
        }
    }
}

thread_local! {
    static LINE: Rc<Line> = Rc::default();
}

/// Sends a report after the ones before (from the main loop).
pub fn send(kind: Report, id: &str, job: impl Future<Output = ()> + 'static) {
    LINE.with(Rc::clone).send(LIMIT, kind, id, job);
}

/// Does `job` without holding the reports up; ending the app waits for it as for them (from the main loop).
pub fn beside(job: impl Future<Output = ()> + 'static) {
    LINE.with(Rc::clone).beside(&gtk::glib::MainContext::default(), job);
}

/// Nothing is on its way any more.
pub fn idle() -> bool {
    LINE.with(|l| l.idle())
}

/// Until nothing is on its way any more, or too long.
pub async fn finished() {
    LINE.with(Rc::clone).finished(LAST).await;
}

/// `report`, given up after [LIMIT].
pub async fn in_time(report: impl Future<Output = anyhow::Result<()>>) -> anyhow::Result<()> {
    tokio::time::timeout(LIMIT, report).await?
}

#[cfg(test)]
mod tests {
    use super::*;
    use Report::*;

    type Log = Rc<RefCell<Vec<String>>>;

    /// Sends what takes `ms`.
    fn send(line: &Rc<Line>, log: &Log, kind: Report, id: &str, ms: u64) {
        let (l, name) = (log.clone(), format!("{id} {kind:?}"));
        line.send(Duration::from_millis(100), kind, id, async move {
            l.borrow_mut().push(name.clone());
            gtk::glib::timeout_future(Duration::from_millis(ms)).await;
            l.borrow_mut().push(format!("{name} done"));
        });
    }

    fn run(ctx: &gtk::glib::MainContext, line: &Rc<Line>) {
        ctx.block_on(line.finished(Duration::from_secs(5)));
        assert!(line.idle());
    }

    #[test]
    fn one_at_a_time_the_newest_waits_and_stopped_is_last() {
        let ctx = gtk::glib::MainContext::new();
        ctx.with_thread_default(|| {
            let (line, log) = (Rc::<Line>::default(), Log::default());
            // The first ones take longest: sent at once they would arrive the other way round.
            for (n, (id, kind)) in [("a", Start), ("a", Progress), ("a", Progress), ("m", Progress), ("a", Stopped), ("b", Start), ("b", Progress)].into_iter().enumerate() {
                send(&line, &log, kind, id, 40 - 5 * n as u64);
            }
            run(&ctx, &line);
            assert_eq!(*log.borrow(), ["a Start", "a Start done", "m Progress", "m Progress done", "a Stopped", "a Stopped done", "b Start", "b Start done", "b Progress", "b Progress done"]);
            // And it goes on afterwards.
            log.borrow_mut().clear();
            send(&line, &log, Progress, "b", 1);
            run(&ctx, &line);
            assert_eq!(*log.borrow(), ["b Progress", "b Progress done"]);
        })
        .unwrap();
    }

    #[test]
    fn a_stopped_without_an_answer_doesnt_hold_the_next_film_up_and_still_counts() {
        let ctx = gtk::glib::MainContext::new();
        ctx.with_thread_default(|| {
            let (line, log) = (Rc::<Line>::default(), Log::default());
            send(&line, &log, Stopped, "a", 400);
            send(&line, &log, Start, "b", 1);
            let since = Instant::now();
            run(&ctx, &line);
            assert_eq!(*log.borrow(), ["a Stopped", "b Start", "b Start done", "a Stopped done"]);
            // Ending the app waits for it as well, but not for ever.
            assert!(since.elapsed() >= Duration::from_millis(400));
            send(&line, &log, Stopped, "a", 3000);
            let since = Instant::now();
            ctx.block_on(line.finished(Duration::from_millis(200)));
            assert!(!line.idle() && since.elapsed() < Duration::from_millis(1500));
        })
        .unwrap();
    }

    /// (The server still has to end its conversion.)
    #[test]
    fn what_comes_after_stopped_holds_only_the_end_of_the_app_up() {
        let ctx = gtk::glib::MainContext::new();
        ctx.with_thread_default(|| {
            let (line, log) = (Rc::<Line>::default(), Log::default());
            let (l, l2, c) = (line.clone(), log.clone(), ctx.clone());
            line.send(Duration::from_millis(100), Stopped, "a", async move {
                l.beside(&c, async move {
                    gtk::glib::timeout_future(Duration::from_millis(300)).await;
                    l2.borrow_mut().push("a ended".into());
                });
            });
            send(&line, &log, Start, "b", 1);
            run(&ctx, &line);
            assert_eq!(*log.borrow(), ["b Start", "b Start done", "a ended"]);
        })
        .unwrap();
    }
}

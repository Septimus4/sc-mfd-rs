//! Runs slow device commands on a worker thread, always using the newest value. A failed one is retried until it
//! works (the device may be unplugged or still starting up).
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

struct St<T> {
    want: Option<T>,
    round: u64,
    done: Option<(T, u64)>,
    stop: bool,
    started: bool,
}

pub struct Latest<T: Clone + PartialEq + Send + 'static> {
    name: String,
    apply: Arc<dyn Fn(&T) -> bool + Send + Sync>,
    retry: Vec<f64>,
    st: Arc<(Mutex<St<T>>, Condvar)>,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl<T: Clone + PartialEq + Send + 'static> Latest<T> {
    pub fn new(name: &str, apply: impl Fn(&T) -> bool + Send + Sync + 'static) -> Self {
        Latest {
            name: name.into(),
            apply: Arc::new(apply),
            retry: vec![1.0, 2.0, 5.0, 10.0, 30.0],
            st: Arc::new((
                Mutex::new(St { want: None, round: 0, done: None, stop: false, started: false }),
                Condvar::new(),
            )),
            thread: Mutex::new(None),
        }
    }

    pub fn set(&self, value: T) {
        let (m, c) = &*self.st;
        let mut s = m.lock().unwrap();
        if s.stop || s.want.as_ref() == Some(&value) {
            return;
        }
        s.want = Some(value);
        self.start(&mut s);
        c.notify_all();
    }

    fn settled(s: &St<T>) -> bool {
        match &s.want {
            None => true,
            Some(w) => s.done.as_ref().map(|(v, r)| v == w && *r == s.round).unwrap_or(false),
        }
    }

    pub fn is_settled(&self) -> bool {
        Self::settled(&self.st.0.lock().unwrap())
    }

    /// Send the current value again: the device may have forgotten it.
    pub fn refresh(&self) {
        let (m, c) = &*self.st;
        m.lock().unwrap().round += 1;
        c.notify_all();
    }

    /// Send one last value (if given), then stop. True if the device accepted everything.
    pub fn close(&self, value: Option<T>, timeout: f64) -> bool {
        {
            let (m, c) = &*self.st;
            let mut s = m.lock().unwrap();
            if let Some(v) = value {
                s.want = Some(v);
                self.start(&mut s);
            }
            s.stop = true;
            c.notify_all();
        }
        if let Some(t) = self.thread.lock().unwrap().take() {
            let until = std::time::Instant::now() + Duration::from_secs_f64(timeout);
            while !t.is_finished() && std::time::Instant::now() < until {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        self.is_settled()
    }

    fn start(&self, s: &mut St<T>) {
        if s.started {
            return;
        }
        s.started = true;
        let st = self.st.clone();
        let apply = self.apply.clone();
        let retry = self.retry.clone();
        let name = self.name.clone();
        let h = std::thread::Builder::new().name(name.clone()).spawn(move || {
            let (m, c) = &*st;
            let (mut fails, mut last_tries) = (0usize, 0);
            loop {
                let job = {
                    let mut s = c.wait_while(m.lock().unwrap(), |s| !s.stop && Self::settled(s)).unwrap();
                    if Self::settled(&s) {
                        return;
                    }
                    s.done = None;
                    (s.want.clone().unwrap(), s.round)
                };
                let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| apply(&job.0))).unwrap_or(false);
                if ok {
                    if fails > 0 {
                        log::info!("{name}: responding again");
                    }
                    fails = 0;
                    m.lock().unwrap().done = Some(job);
                    continue;
                }
                fails += 1;
                if fails == 1 {
                    log::warn!("{name}: no response, will keep trying");
                }
                let stopping = {
                    let s = m.lock().unwrap();
                    if !s.stop {
                        let delay = retry[fails.min(retry.len()) - 1];
                        let _ = c.wait_timeout_while(s, Duration::from_secs_f64(delay), |s| {
                            !s.stop && s.want.as_ref() == Some(&job.0) && s.round == job.1
                        });
                        false
                    } else {
                        true
                    }
                };
                if stopping {
                    last_tries += 1;
                    if last_tries >= 3 {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(300));
                }
            }
        });
        *self.thread.lock().unwrap() = h.ok();
    }
}

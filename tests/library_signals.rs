//! Calling the library must not take the host process's signals from it.
#![cfg(unix)]

use std::io::{self, BufReader, Cursor, Read};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Barrier;
use std::{mem, ptr, thread};
use trunc::{run, Config, RunOutcome};

static HEARD_BY_HOST: AtomicUsize = AtomicUsize::new(0);

extern "C" fn host_handler(_signal: i32) {
    HEARD_BY_HOST.fetch_add(1, Ordering::SeqCst);
}

fn install_host_handlers() {
    for signal in [libc::SIGINT, libc::SIGTERM] {
        // SAFETY: the action is fully set up, and its handler only touches an atomic.
        let status = unsafe {
            let mut action: libc::sigaction = mem::zeroed();
            action.sa_sigaction = host_handler as *const () as usize;
            libc::sigemptyset(&mut action.sa_mask);
            libc::sigaction(signal, &action, ptr::null_mut())
        };
        assert_eq!(status, 0, "{}", io::Error::last_os_error());
    }
}

fn assert_host_handlers_are_installed() {
    for signal in [libc::SIGINT, libc::SIGTERM] {
        // SAFETY: a null new action only reads the current one into `current`.
        let current = unsafe {
            let mut current: libc::sigaction = mem::zeroed();
            assert_eq!(libc::sigaction(signal, ptr::null(), &mut current), 0);
            current
        };
        assert_eq!(
            current.sa_sigaction, host_handler as *const () as usize,
            "signal {signal} no longer reaches the host's handler"
        );
    }
}

fn config() -> Config {
    Config {
        first: 1,
        last: 1,
        match_first: 0,
        match_last: 0,
        context: 0,
        width: 0,
        pattern: None,
    }
}

/// Runs `before_eof` once the input is read, while `run` is still in progress.
struct AtEof<F: FnMut()> {
    input: Cursor<&'static str>,
    before_eof: F,
}

impl<F: FnMut()> Read for AtEof<F> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = self.input.read(buffer)?;
        if count == 0 {
            (self.before_eof)();
        }
        Ok(count)
    }
}

fn assert_run_completes(before_eof: impl FnMut()) {
    let reader = BufReader::new(AtEof {
        input: Cursor::new("1\n2\n3\n"),
        before_eof,
    });
    let mut output = Vec::new();

    let outcome = run(reader, &mut output, config()).unwrap();

    assert_eq!(outcome, RunOutcome::Completed);
    assert_eq!(
        String::from_utf8(output).unwrap(),
        "1\n[... 1 lines truncated ...]\n3\n"
    );
}

#[test]
fn host_signal_handlers_survive_a_run() {
    install_host_handlers();
    assert_run_completes(|| {});
    assert_host_handlers_are_installed();
}

#[test]
fn a_signal_during_concurrent_runs_goes_to_the_host() {
    install_host_handlers();
    let both_running = Barrier::new(2);
    let signalled = Barrier::new(2);

    thread::scope(|scope| {
        scope.spawn(|| {
            assert_run_completes(|| {
                both_running.wait();
                // SAFETY: `raise` has no preconditions, and the host's handler is installed.
                assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
                signalled.wait();
            });
        });
        scope.spawn(|| {
            assert_run_completes(|| {
                both_running.wait();
                signalled.wait();
            });
        });
    });

    assert_eq!(HEARD_BY_HOST.load(Ordering::SeqCst), 1);
    assert_host_handlers_are_installed();
}

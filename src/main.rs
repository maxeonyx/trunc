//! trunc - Smart truncation for pipe output
//!
//! Shows the first N and last M lines of stdin, with an optional
//! pattern-matching mode that extracts matches from the middle.
//!
//! Streams output: first lines and early matches appear immediately, while
//! recent matches and the final tail are emitted during finalization.

use clap::Parser;
use std::env;
use std::ffi::OsString;
use std::io;
use std::process;
use trunc::{run_interruptible, Config, RunError, RunOutcome};

const AFTER_HELP: &str = "Examples:\n  $ seq 1 100 | trunc\n  $ seq 1 100 | trunc --first 10 --last 20\n  $ printf '%s\\n' ok WARNING done | trunc WARNING\n  $ python3 -c \"print('x'*240); print('timeout after 30s'); print('y'*240)\" | trunc --width 20 timeout";
const MAX_NUMERIC_LIMIT: usize = 1_000_000;

/// Smart truncation for pipe output - like head+tail combined.
///
/// Shows the first N and last M lines of stdin, with optional pattern matching
/// to extract relevant lines from the middle.
#[derive(Parser, Debug)]
#[command(name = "trunc", version, about, after_help = AFTER_HELP)]
struct Args {
    /// Number of lines to show from start
    #[arg(
        short = 'f',
        long = "first",
        default_value = "30",
        visible_alias = "head",
        short_alias = 'H',
        value_parser = parse_numeric_limit
    )]
    first: usize,

    /// Number of lines to show from end
    #[arg(
        short = 'l',
        long = "last",
        default_value = "30",
        visible_alias = "tail",
        short_alias = 'T',
        value_parser = parse_numeric_limit
    )]
    last: usize,

    /// Shorthand: set both --match-first and --match-last
    #[arg(
        short = 'm',
        long = "matches",
        default_value = "3",
        value_parser = parse_numeric_limit
    )]
    matches: usize,

    /// Number of earliest matches to show in pattern mode (overrides --matches for the first side)
    #[arg(long = "match-first", value_parser = parse_numeric_limit)]
    match_first: Option<usize>,

    /// Number of latest matches to show in pattern mode (overrides --matches for the last side)
    #[arg(long = "match-last", value_parser = parse_numeric_limit)]
    match_last: Option<usize>,

    /// Lines of context around each match
    #[arg(
        short = 'C',
        long = "context",
        default_value = "3",
        value_parser = parse_numeric_limit
    )]
    context: usize,

    /// Chars to show at start/end of long lines (0 = no limit)
    #[arg(
        short = 'w',
        long = "width",
        default_value = "100",
        value_parser = parse_numeric_limit
    )]
    width: usize,

    /// Regex to search for in the middle section, in Rust syntax: `a|b` for either, `(?i)` to ignore case. Never a file: input is read only from stdin
    pattern: Option<String>,
}

fn parse_numeric_limit(value: &str) -> Result<usize, String> {
    let parsed = value
        .parse::<usize>()
        .map_err(|error| format!("expected a non-negative integer: {error}"))?;

    if parsed > MAX_NUMERIC_LIMIT {
        return Err(format!("maximum supported value is {MAX_NUMERIC_LIMIT}"));
    }

    Ok(parsed)
}

impl From<Args> for Config {
    fn from(args: Args) -> Self {
        Self {
            first: args.first,
            last: args.last,
            match_first: args.match_first.unwrap_or(args.matches),
            match_last: args.match_last.unwrap_or(args.matches),
            context: args.context,
            width: args.width,
            pattern: args.pattern,
        }
    }
}

fn main() {
    if try_handle_version_request() {
        return;
    }

    let args = Args::parse();
    let stdin = io::stdin();
    let stdout = io::stdout();

    interrupt::catch();

    match run_interruptible(stdin.lock(), stdout.lock(), args.into(), interrupt::pending) {
        Ok(RunOutcome::Completed | RunOutcome::BrokenPipe) => {}
        Ok(RunOutcome::Interrupted(signal)) => {
            process::exit(signal.exit_code());
        }
        Err(RunError::InvalidPattern(error)) => {
            eprintln!("Invalid regex pattern: {error}");
            process::exit(1);
        }
        Err(RunError::Read(error)) => {
            eprintln!("Error reading input: {error}");
            process::exit(1);
        }
        Err(RunError::Write(error)) => {
            eprintln!("Error writing output: {error}");
            process::exit(1);
        }
    }
}

fn try_handle_version_request() -> bool {
    let args: Vec<OsString> = env::args_os().skip(1).collect();

    if is_version_json_request(&args) {
        println!(
            "{{\"package\":\"trunc\",\"binary\":\"trunc\",\"version\":\"{}\"}}",
            env!("CARGO_PKG_VERSION")
        );
        return true;
    }

    if is_version_request(&args) {
        println!("trunc {}", env!("CARGO_PKG_VERSION"));
        return true;
    }

    false
}

fn is_version_request(args: &[OsString]) -> bool {
    args.len() == 1 && is_version_flag(&args[0])
}

fn is_version_json_request(args: &[OsString]) -> bool {
    args.iter().any(is_version_flag)
        && args.iter().any(|arg| arg == "--json")
        && args
            .iter()
            .all(|arg| is_version_flag(arg) || arg == "--json")
}

fn is_version_flag(arg: &OsString) -> bool {
    arg == "--version" || arg == "-V"
}

/// SIGINT and SIGTERM end the input rather than the process, so the tail still gets printed.
#[cfg(unix)]
mod interrupt {
    use std::sync::atomic::{AtomicI32, Ordering};
    use std::{mem, ptr};
    use trunc::InterruptSignal;

    static PENDING: AtomicI32 = AtomicI32::new(0);

    pub fn catch() {
        for signal in [libc::SIGINT, libc::SIGTERM] {
            // SAFETY: the action is fully set up, and `record` is async-signal-safe.
            // `sigaction` can't fail: both signals can be caught, and the pointers are valid.
            unsafe {
                let mut action: libc::sigaction = mem::zeroed();
                action.sa_sigaction = record as *const () as usize;
                libc::sigemptyset(&mut action.sa_mask);
                libc::sigaction(signal, &action, ptr::null_mut());
            }
        }
    }

    pub fn pending() -> Option<InterruptSignal> {
        match PENDING.load(Ordering::SeqCst) {
            libc::SIGINT => Some(InterruptSignal::SigInt),
            libc::SIGTERM => Some(InterruptSignal::SigTerm),
            _ => None,
        }
    }

    extern "C" fn record(signal: i32) {
        PENDING.store(signal, Ordering::SeqCst);

        // Ends a blocked read of stdin, so the main loop notices the signal.
        // SAFETY: `close` is async-signal-safe, and this process opens nothing that could reuse fd 0.
        unsafe {
            libc::close(libc::STDIN_FILENO);
        }
    }
}

#[cfg(not(unix))]
mod interrupt {
    use trunc::InterruptSignal;

    pub fn catch() {}

    pub fn pending() -> Option<InterruptSignal> {
        None
    }
}

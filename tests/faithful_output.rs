//! What `trunc` hides, its reader never sees, so everything it shows and says must be true.

use assert_cmd::Command;
use std::cell::Cell;
use std::io::{self, BufReader, Read};
use trunc::{run, run_interruptible, Config, InterruptSignal, RunError, RunOutcome};

fn numbered(lines: std::ops::RangeInclusive<usize>) -> String {
    lines.map(|number| format!("{number}\n")).collect()
}

fn trunc(args: &[&str], input: impl Into<Vec<u8>>) -> String {
    let output = Command::new(assert_cmd::cargo::cargo_bin!("trunc"))
        .args(args)
        .write_stdin(input)
        .assert()
        .success();
    String::from_utf8(output.get_output().stdout.clone()).expect("output should be UTF-8")
}

#[test]
fn tail_lines_from_above_a_streamed_match_are_announced() {
    assert_eq!(
        trunc(
            &["-f", "3", "-l", "10", "-C", "1", "^25$"],
            numbered(1..=30)
        ),
        "1\n2\n3\n\
         [... 20 lines truncated, match 1 shown ...]\n\
         24\n25\n26\n\
         [... the other 7 of the last 10 lines, going back to line 21 ...]\n\
         21\n22\n23\n27\n28\n29\n30\n"
    );
}

#[test]
fn lines_above_a_match_in_short_input_are_announced() {
    assert_eq!(
        trunc(&["-f", "3", "-l", "10", "-C", "1", "^8$"], numbered(1..=12)),
        "1\n2\n3\n\
         [... 3 lines truncated, match 1 shown ...]\n\
         7\n8\n9\n\
         [... the other 6 of the last 9 lines, going back to line 4 ...]\n\
         4\n5\n6\n10\n11\n12\n"
    );
}

#[test]
fn matches_in_the_tail_do_not_displace_the_last_matches_from_the_middle() {
    assert_eq!(
        trunc(
            &[
                "-f",
                "1",
                "-l",
                "3",
                "-m",
                "1",
                "-C",
                "0",
                "^(10|50|60|99)$"
            ],
            numbered(1..=100)
        ),
        "1\n\
         [... 8 lines truncated, match 1 shown ...]\n\
         10\n\
         [... 49 lines and 1 matches truncated, match 3 shown ...]\n\
         60\n\
         [... 37 lines truncated ...]\n\
         98\n99\n100\n"
    );
}

#[test]
fn matches_shown_as_context_are_not_counted_as_truncated() {
    assert_eq!(
        trunc(
            &[
                "-f",
                "1",
                "-l",
                "1",
                "-m",
                "1",
                "-C",
                "2",
                "^(10|11|40|60)$"
            ],
            numbered(1..=100)
        ),
        "1\n\
         [... 6 lines truncated, match 1 shown ...]\n\
         8\n9\n10\n11\n12\n\
         [... 45 lines and 1 matches truncated, match 4 shown ...]\n\
         58\n59\n60\n61\n62\n\
         [... 37 lines truncated ...]\n\
         100\n"
    );
}

#[test]
fn matches_shown_in_the_tail_are_not_counted_as_truncated() {
    assert_eq!(
        trunc(
            &["-f", "1", "-l", "2", "-m", "0", "^(5|10)$"],
            numbered(1..=10)
        ),
        "1\n[... 7 lines and 1 matches truncated (2 total) ...]\n9\n10\n"
    );
}

#[test]
fn crlf_line_endings_are_kept() {
    assert_eq!(
        trunc(
            &["-f", "1", "-l", "1", "-C", "0", "-w", "2", "match$"],
            format!("one\r\ntwo\r\nmatch\r\n{}\r\n", "x".repeat(50))
        ),
        "one\r\n[... 1 lines truncated, match 1 shown ...]\nmatch\r\nxx[... 46 chars ...]xx\r\n"
    );
}

#[cfg(unix)]
#[test]
fn an_argument_that_is_not_utf8_is_a_usage_error() {
    use std::os::unix::ffi::OsStrExt;

    Command::new(assert_cmd::cargo::cargo_bin!("trunc"))
        .arg(std::ffi::OsStr::from_bytes(b"\xff"))
        .assert()
        .code(2);
}

/// Runs `trunc` with too little memory to hold `input`, which it reads from `sh`.
#[cfg(unix)]
fn trunc_in_64_mib(input: &str, args: &[&str]) -> String {
    let output = std::process::Command::new("sh")
        .args([
            "-c",
            &format!(r#"{input} | (ulimit -v 65536; exec "$0" "$@")"#),
        ])
        .arg(assert_cmd::cargo::cargo_bin!("trunc"))
        .args(args)
        .output()
        .expect("sh should run");
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).expect("output should be UTF-8")
}

#[cfg(unix)]
#[test]
fn a_line_longer_than_memory_is_truncated() {
    assert_eq!(
        trunc_in_64_mib("head -c 100000000 /dev/zero | tr '\\0' x", &["-w", "2"]),
        "xx[... 99999996 chars ...]xx\n"
    );
}

#[cfg(unix)]
#[test]
fn long_lines_in_the_tail_are_held_truncated() {
    let line = "head -c 5000000 /dev/zero | tr '\\0' x; echo;";
    let input = format!("for line in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16; do {line} done");

    assert_eq!(
        trunc_in_64_mib(&input, &["-f", "0", "-w", "2", "absent"]),
        "xx[... 4999996 chars ...]xx\n".repeat(16)
    );
}

/// Yields `text`, then an error, and says when it got that far.
struct FailsAfter<'a> {
    text: &'a [u8],
    has_failed: &'a Cell<bool>,
}

impl Read for FailsAfter<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.text.is_empty() {
            self.has_failed.set(true);
            return Err(io::Error::other("input failed"));
        }
        self.text.read(buffer)
    }
}

fn config(pattern: Option<&str>) -> Config {
    Config {
        first: 1,
        last: 3,
        match_first: 1,
        match_last: 1,
        context: 0,
        width: 0,
        pattern: pattern.map(str::to_owned),
    }
}

#[test]
fn a_read_error_still_shows_what_was_received() {
    let has_failed = Cell::new(false);
    let reader = FailsAfter {
        text: b"1\n2\n3\n4\n5\n6",
        has_failed: &has_failed,
    };
    let mut output = Vec::new();

    let result = run(BufReader::new(reader), &mut output, config(None));

    assert!(matches!(result, Err(RunError::Read(_))), "{result:?}");
    assert_eq!(
        String::from_utf8_lossy(&output),
        "1\n[... 2 lines truncated ...]\n4\n5\n6\n"
    );
}

#[test]
fn an_interruption_that_ends_the_read_shows_the_tail_once_and_says_so() {
    let has_failed = Cell::new(false);
    let reader = FailsAfter {
        text: b"1\n2\n3\n4\n5\n6\n",
        has_failed: &has_failed,
    };
    let mut output = Vec::new();

    let result = run_interruptible(
        BufReader::new(reader),
        &mut output,
        config(Some("3")),
        || has_failed.get().then_some(InterruptSignal::SigInt),
    );

    assert!(
        matches!(result, Ok(RunOutcome::Interrupted(InterruptSignal::SigInt))),
        "{result:?}"
    );
    assert_eq!(
        String::from_utf8_lossy(&output),
        "1\n[... 1 lines truncated, match 1 shown ...]\n3\n[... 0 lines truncated, interrupted ...]\n4\n5\n6\n"
    );
}

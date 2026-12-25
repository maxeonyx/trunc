//! A long line that matched is cut around its match, so that the reader can see it.

use assert_cmd::Command;

fn trunc(args: &[&str], input: &str) -> String {
    let output = Command::new(assert_cmd::cargo::cargo_bin!("trunc"))
        .args(args)
        .write_stdin(input)
        .assert()
        .success();
    String::from_utf8(output.get_output().stdout.clone()).expect("output should be UTF-8")
}

#[test]
fn a_match_in_the_middle_of_a_long_line_is_shown_and_its_context_lines_are_cut_as_usual() {
    let (x, y) = ("x".repeat(150), "y".repeat(150));
    let context = "-".repeat(300);
    let cut_context = format!("{0}[... 100 chars ...]{0}", "-".repeat(100));

    assert_eq!(
        trunc(
            &["-f", "1", "-l", "1", "-C", "1", "timeout"],
            &format!("1\n2\n{context}\n{x}timeout{y}\n{context}\n6\n7\n")
        ),
        format!(
            "1\n[... 1 lines truncated, match 1 shown ...]\n{cut_context}\n\
             {}[... 54 chars ...]{}timeout{}[... 53 chars ...]{}\n\
             {cut_context}\n[... 1 lines truncated ...]\n7\n",
            "x".repeat(50),
            "x".repeat(46),
            "y".repeat(47),
            "y".repeat(50),
        )
    );
}

#[test]
fn a_match_is_shown_in_a_long_line_among_the_first_or_last_lines() {
    let line = format!("{}timeout{}\n", "x".repeat(100), "y".repeat(100));
    let cut = "xxxxxxxxxx[... 84 chars ...]xxxxxxtimeoutyyyyyyy[... 83 chars ...]yyyyyyyyyy\n";

    assert_eq!(trunc(&["-w", "20", "timeout"], &line), cut);
    assert_eq!(
        trunc(&["-w", "20", "-f", "0", "timeout"], &line),
        // It streams as an early match, before it is known to be in the tail.
        format!("[... 0 lines truncated, match 1 shown ...]\n{cut}")
    );
    assert_eq!(
        trunc(&["-w", "20", "-f", "0", "-m", "0", "timeout"], &line),
        cut
    );
}

#[test]
fn matches_that_a_cut_still_hides_are_counted_in_its_marker() {
    let x = "x".repeat(100);

    assert_eq!(
        trunc(
            &["-w", "20", "timeout"],
            &format!("timeout{x}timeout{x}timeout{x}timeout{x}timeout\n")
        ),
        "timeoutxxx[... 91 chars ...]xxxxxxtimeoutxxxxxxx\
         [... 304 chars and 2 matches ...]xxxtimeout\n"
    );
}

#[test]
fn a_match_that_the_edge_of_a_cut_would_split_is_shown_whole() {
    let line = |before, after| format!("{}timeout{}\n", "x".repeat(before), "y".repeat(after));

    assert_eq!(
        trunc(&["-w", "20", "timeout"], &line(17, 100)),
        format!(
            "{}timeoutyyyyyyy[... 83 chars ...]yyyyyyyyyy\n",
            "x".repeat(17)
        )
    );
    assert_eq!(
        trunc(&["-w", "20", "timeout"], &line(100, 17)),
        format!(
            "xxxxxxxxxx[... 84 chars ...]xxxxxxtimeout{}\n",
            "y".repeat(17)
        )
    );
}

#[test]
fn a_match_longer_than_the_width_shows_both_its_ends() {
    let (x, y) = ("x".repeat(100), "y".repeat(100));

    assert_eq!(
        trunc(
            &["-w", "20", "error.*timeout"],
            &format!("{x}error {} timeout{y}\n", "-".repeat(100))
        ),
        "xxxxxxxxxx[... 90 chars ...]error ----[... 94 chars ...]-- timeout\
         [... 90 chars ...]yyyyyyyyyy\n"
    );
    // A marker is never longer than what it replaces, so even no width shows a short match whole.
    assert_eq!(
        trunc(&["-w", "1", "timeout"], &format!("{x}timeout{y}\n")),
        "[... 100 chars ...]timeout[... 100 chars ...]\n"
    );
}

#[test]
fn a_match_among_wide_characters_and_colour_codes_is_shown() {
    assert_eq!(
        trunc(
            &["-w", "20", "時間切れ"],
            &format!(
                "{}\x1b[31m時間切れ\x1b[0m{}\r\n",
                "🎉".repeat(100),
                "é".repeat(100)
            )
        ),
        format!(
            "{}[... 87 chars ...]🎉🎉🎉\x1b[31m時間切れ\x1b[0méééé[... 86 chars ...]{}\r\n",
            "🎉".repeat(10),
            "é".repeat(10)
        )
    );
}

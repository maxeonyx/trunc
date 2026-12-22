use help_test::HelpTest;

const SAMPLE_INPUT: &[u8] = b"line 1\nline 2\nwarning\nline 4\n";

#[test]
fn help_examples() {
    // Only the examples get input: `--help` can exit before it is written.
    let examples: [&[&str]; 4] = [
        &[],
        &["--first", "10", "--last", "20"],
        &["WARNING"],
        &["--width", "20", "timeout"],
    ];

    examples
        .into_iter()
        .fold(
            HelpTest::new("trunc").page(&[], |_| {}),
            |help_test, args| help_test.example(&[], args, |fixture| fixture.stdin(SAMPLE_INPUT)),
        )
        .run();
}

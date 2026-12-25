use regex::Regex;
use std::collections::VecDeque;
use std::io::{self, BufRead, Read, Write};
use std::mem;
use std::ops::Range;

#[derive(Clone, Debug)]
pub struct Config {
    pub first: usize,
    pub last: usize,
    pub match_first: usize,
    pub match_last: usize,
    pub context: usize,
    pub width: usize,
    pub pattern: Option<String>,
}

#[derive(Debug)]
pub enum RunError {
    InvalidPattern(regex::Error),
    Read(io::Error),
    Write(io::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunOutcome {
    Completed,
    BrokenPipe,
    Interrupted(InterruptSignal),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InterruptSignal {
    SigInt,
    SigTerm,
}

impl InterruptSignal {
    pub fn exit_code(self) -> i32 {
        match self {
            Self::SigInt => 130,
            Self::SigTerm => 143,
        }
    }
}

pub fn run<R: BufRead, W: Write>(
    reader: R,
    writer: W,
    config: Config,
) -> Result<RunOutcome, RunError> {
    run_interruptible(reader, writer, config, || None)
}

/// Like [`run`], but finishes early once `interrupted` returns a signal.
///
/// It is asked after each read, so whoever catches the signal must also end a blocked read.
pub fn run_interruptible<R: BufRead, W: Write>(
    mut reader: R,
    mut writer: W,
    config: Config,
    interrupted: impl Fn() -> Option<InterruptSignal>,
) -> Result<RunOutcome, RunError> {
    let mut truncator = Truncator::new(config).map_err(RunError::InvalidPattern)?;

    match truncate(&mut truncator, &mut reader, &mut writer, interrupted) {
        Ok(InputEnd::Eof) => Ok(RunOutcome::Completed),
        Ok(InputEnd::Interrupted(signal)) => Ok(RunOutcome::Interrupted(signal)),
        Ok(InputEnd::Failed(error)) => Err(RunError::Read(error)),
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(RunOutcome::BrokenPipe),
        Err(error) => Err(RunError::Write(error)),
    }
}

enum InputEnd {
    Eof,
    Interrupted(InterruptSignal),
    Failed(io::Error),
}

/// However the input ends, everything received is accounted for in the output.
fn truncate<R: BufRead, W: Write>(
    truncator: &mut Truncator,
    reader: &mut R,
    writer: &mut W,
    interrupted: impl Fn() -> Option<InterruptSignal>,
) -> io::Result<InputEnd> {
    let end = loop {
        let mut line = InputLine::default();
        let read = line.read(reader, truncator.droppable_width());

        if matches!(read, Ok(ReadEnd::Newline)) || !line.rest.is_empty() {
            truncator.process_line(&line, writer)?;
        }
        if let Some(signal) = interrupted() {
            break InputEnd::Interrupted(signal);
        }
        match read {
            Ok(ReadEnd::Newline) => {}
            Ok(ReadEnd::Eof) => break InputEnd::Eof,
            Err(error) => break InputEnd::Failed(error),
        }
    };

    truncator.finish(writer, matches!(end, InputEnd::Interrupted(_)))?;
    Ok(end)
}

enum ReadEnd {
    Newline,
    Eof,
}

/// A line as read. The middle of one too long to hold is counted, not kept.
#[derive(Default)]
struct InputLine {
    start: String,
    dropped: usize,
    rest: Vec<u8>,
}

impl InputLine {
    fn read<R: BufRead>(&mut self, reader: &mut R, width: Option<usize>) -> io::Result<ReadEnd> {
        let limit = width.map_or(usize::MAX, |width| {
            width.saturating_mul(8).saturating_add(64 * 1024)
        });

        loop {
            let room = limit - self.rest.len();
            let bytes_read = reader
                .by_ref()
                .take(room as u64)
                .read_until(b'\n', &mut self.rest)?;

            if self.rest.last() == Some(&b'\n') {
                self.rest.pop();
                return Ok(ReadEnd::Newline);
            }
            match width {
                Some(width) if bytes_read == room => self.drop_middle(width),
                _ => return Ok(ReadEnd::Eof),
            }
        }
    }

    fn drop_middle(&mut self, width: usize) {
        // A char is at most 4 bytes, and a `\r` may end the line. Cutting at the start of a char,
        // or after 3 stray continuation bytes, leaves the lossy decoding of both sides unchanged.
        let latest = self.rest.len() - 4 * width - 1;
        let cut = (latest - 3..=latest)
            .rev()
            .find(|&index| self.rest[index] & 0xC0 != 0x80)
            .unwrap_or(latest);

        let text = String::from_utf8_lossy(&self.rest[..cut]);
        self.dropped += text.chars().count();
        if self.start.is_empty() {
            self.start = text.chars().take(width).collect();
            self.dropped -= width;
        }
        self.rest.drain(..cut);
    }
}

struct Line {
    number: usize,
    text: String,
    match_number: Option<usize>,
    shown: bool,
}

struct Truncator {
    config: Config,
    pattern: Option<Regex>,
    line_number: usize,
    total_matches: usize,
    last_shown: usize,
    stream_until: usize,
    /// The tail, and before it the context of its first line.
    recent: VecDeque<Line>,
    /// Matches above the tail that were not streamed.
    unstreamed_matches: usize,
    /// The latest of those, as line number and match number.
    late_matches: VecDeque<(usize, usize)>,
    /// Those with their context, each line once.
    late_lines: VecDeque<Line>,
    late_until: usize,
}

impl Truncator {
    fn new(mut config: Config) -> Result<Self, regex::Error> {
        let pattern = config.pattern.as_deref().map(Regex::new).transpose()?;
        if pattern.is_none() {
            config.context = 0;
        }

        Ok(Self {
            config,
            pattern,
            line_number: 0,
            total_matches: 0,
            last_shown: 0,
            stream_until: 0,
            recent: VecDeque::new(),
            unstreamed_matches: 0,
            late_matches: VecDeque::new(),
            late_lines: VecDeque::new(),
            late_until: 0,
        })
    }

    /// The width to keep at each end of a long line, if its middle isn't needed.
    fn droppable_width(&self) -> Option<usize> {
        (self.pattern.is_none() && self.config.width > 0).then_some(self.config.width)
    }

    fn process_line<W: Write>(&mut self, line: &InputLine, writer: &mut W) -> io::Result<()> {
        self.line_number += 1;
        let rest = String::from_utf8_lossy(&line.rest);
        // The `\r` of a `\r\n` ending is passed on, but is not part of the line's text.
        let (rest, carriage_return) = match rest.strip_suffix('\r') {
            Some(rest) => (rest, "\r"),
            None => (&*rest, ""),
        };
        let mut text = truncate_line(
            &line.start,
            line.dropped,
            rest,
            self.config.width,
            self.pattern.as_ref(),
        );
        text.push_str(carriage_return);

        if self.line_number <= self.config.first {
            writeln!(writer, "{text}")?;
            self.last_shown = self.line_number;
            return writer.flush();
        }

        let is_match = self
            .pattern
            .as_ref()
            .is_some_and(|pattern| pattern.is_match(rest));
        self.total_matches += usize::from(is_match);
        let match_number = is_match.then_some(self.total_matches);
        self.recent.push_back(Line {
            number: self.line_number,
            text,
            match_number,
            shown: false,
        });

        self.stream_early_match(match_number, writer)?;
        self.keep_late_match();
        if self.recent.len() > self.config.last.saturating_add(self.config.context) {
            self.recent.pop_front();
        }
        Ok(())
    }

    /// Shows the newest line if it is an early match or in the context after one.
    fn stream_early_match<W: Write>(
        &mut self,
        match_number: Option<usize>,
        writer: &mut W,
    ) -> io::Result<()> {
        let mut from = self.line_number;

        if let Some(match_number) = match_number.filter(|n| *n <= self.config.match_first) {
            from = self.context_start(self.line_number);
            let gap = from - self.last_shown - 1;
            if gap > 0 || match_number == 1 {
                writeln!(
                    writer,
                    "[... {gap} lines truncated, match {match_number} shown ...]"
                )?;
            }
            self.stream_until = self.line_number.saturating_add(self.config.context);
        } else if self.line_number > self.stream_until {
            return Ok(());
        }

        let index = self.recent_index(from);
        for line in self.recent.range_mut(index..) {
            writeln!(writer, "{}", line.text)?;
            line.shown = true;
        }
        self.last_shown = self.line_number;
        writer.flush()
    }

    /// Keeps the latest unstreamed matches above the tail. A match is known to be above it only
    /// once it is older than the last `last` lines.
    fn keep_late_match(&mut self) {
        let leaving_tail = self.line_number.saturating_sub(self.config.last);
        if leaving_tail <= self.config.first {
            return;
        }

        let line = &self.recent[self.recent_index(leaving_tail)];
        if let (Some(match_number), false) = (line.match_number, line.shown) {
            self.unstreamed_matches += 1;
            self.late_until = self.late_until.max(self.context_start(leaving_tail) - 1);
            self.late_matches.push_back((leaving_tail, match_number));
            if self.late_matches.len() > self.config.match_last {
                self.late_matches.pop_front();
            }
            let start = self
                .late_matches
                .front()
                .map_or(usize::MAX, |(number, _)| self.context_start(*number));
            while self
                .late_lines
                .front()
                .is_some_and(|line| line.number < start)
            {
                self.late_lines.pop_front();
            }
        }

        if let Some((number, _)) = self.late_matches.back() {
            let until = self
                .line_number
                .min(number.saturating_add(self.config.context));
            while self.late_until < until {
                self.late_until += 1;
                let line = &self.recent[self.recent_index(self.late_until)];
                self.late_lines.push_back(Line {
                    text: line.text.clone(),
                    ..*line
                });
            }
        }
    }

    fn finish<W: Write>(&mut self, writer: &mut W, interrupted: bool) -> io::Result<()> {
        let tail_start = self
            .line_number
            .saturating_sub(self.config.last)
            .max(self.config.first.min(self.line_number))
            + 1;
        let interruption = if interrupted { ", interrupted" } else { "" };

        let hidden_matches = self.show_late_matches(writer, tail_start, interruption)?;

        let tail: Vec<&Line> = self
            .recent
            .iter()
            .filter(|line| line.number >= tail_start && !line.shown)
            .collect();
        let gap = tail_start.saturating_sub(self.last_shown + 1);
        let is_cut = self.line_number > self.config.first.saturating_add(self.config.last);

        match tail.first() {
            // An early match streamed before the lines above it were known to be in the tail.
            Some(line) if line.number < self.last_shown => writeln!(
                writer,
                "[... the other {} of the last {} lines, going back to line {}{interruption} ...]",
                tail.len(),
                self.line_number + 1 - tail_start,
                line.number
            )?,
            _ if gap > 0 || (interrupted && is_cut) => {
                let truncated = if hidden_matches > 0 {
                    format!(
                        "and {hidden_matches} matches truncated ({} total)",
                        self.total_matches
                    )
                } else if self.pattern.is_some() && self.total_matches == 0 && !interrupted {
                    "truncated, 0 matches found".to_string()
                } else {
                    "truncated".to_string()
                };
                writeln!(writer, "[... {gap} lines {truncated}{interruption} ...]")?;
            }
            _ => {}
        }

        for line in tail {
            writeln!(writer, "{}", line.text)?;
        }
        writer.flush()
    }

    /// Returns how many matches are hidden and not yet reported in a marker.
    fn show_late_matches<W: Write>(
        &mut self,
        writer: &mut W,
        tail_start: usize,
        interruption: &str,
    ) -> io::Result<usize> {
        // Context after a late match can reach into the tail, which is shown separately.
        self.late_lines.retain(|line| line.number < tail_start);
        let late_shown = self
            .late_lines
            .iter()
            .filter(|line| line.match_number.is_some())
            .count();
        let mut hidden_matches = self.unstreamed_matches - late_shown;

        for (number, match_number) in mem::take(&mut self.late_matches) {
            let gap = self.context_start(number) - self.last_shown - 1;
            if hidden_matches > 0 {
                writeln!(
                    writer,
                    "[... {gap} lines and {hidden_matches} matches truncated, \
                     match {match_number} shown{interruption} ...]"
                )?;
                hidden_matches = 0;
            } else if gap > 0 || match_number == 1 {
                writeln!(
                    writer,
                    "[... {gap} lines truncated, match {match_number} shown ...]"
                )?;
            }

            let context_end = number.saturating_add(self.config.context);
            let group = self
                .late_lines
                .partition_point(|line| line.number <= context_end);
            for line in self.late_lines.drain(..group) {
                writeln!(writer, "{}", line.text)?;
                self.last_shown = line.number;
            }
        }

        Ok(hidden_matches)
    }

    /// The first unshown line in the context of the line `number`.
    fn context_start(&self, number: usize) -> usize {
        number
            .saturating_sub(self.config.context)
            .max(self.last_shown + 1)
    }

    fn recent_index(&self, number: usize) -> usize {
        self.recent.len() - 1 - (self.line_number - number)
    }
}

/// Lines are measured in chars. A `pattern` needs all of the line to be in `rest`.
fn truncate_line(
    start: &str,
    dropped: usize,
    rest: &str,
    width: usize,
    pattern: Option<&Regex>,
) -> String {
    let rest_start = start.chars().count() + dropped;
    let length = rest_start + rest.chars().count();
    if width == 0 || length <= width.saturating_mul(2) {
        return rest.to_string();
    }

    let matches = || pattern.into_iter().flat_map(|p| matches_in_chars(p, rest));
    let mut text = String::new();
    let mut end = 0;
    for piece in pieces_to_show(length, width, matches) {
        if piece.start > end {
            let hidden = end..piece.start;
            let marker = cut_marker(
                hidden.len(),
                matches().filter(|m| hidden.contains(&m.start)).count(),
            );
            if marker.len() < hidden.len() {
                text.push_str(&marker);
                end = piece.start;
            }
        }
        // What a marker would not shorten is shown, along with the piece after it.
        let shown = end..piece.end.max(end);
        let (source, offset) = if shown.start < rest_start {
            (start, 0)
        } else {
            (rest, rest_start)
        };
        text.extend(source.chars().skip(shown.start - offset).take(shown.len()));
        end = shown.end;
    }
    text
}

/// The two ends of a line longer than `2 * width`. If those would hide part of a match, half of
/// that goes to the first match that the shorter ends don't show.
fn pieces_to_show<M: Iterator<Item = Range<usize>>>(
    length: usize,
    width: usize,
    matches: impl Fn() -> M,
) -> Vec<Range<usize>> {
    let hidden_by_ends = |end: usize| matches().find(|m| m.end > end && m.start < length - end);
    let end = width / 2;
    let half = width - end;
    // Shorter ends show no more, so the second search finds something whenever the first does.
    let Some(found) = hidden_by_ends(width).and_then(|_| hidden_by_ends(end)) else {
        return vec![0..width, length - width..length];
    };
    // A match longer than `2 * half` is itself cut, to its two ends.
    let around = (2 * half).saturating_sub(found.len()) / 2;
    let from = found.start.saturating_sub(around).max(end);
    let to = (found.end + around).max(from + 2 * half).min(length - end);
    let from = from.min(to - 2 * half);
    vec![
        0..end,
        from..from + half,
        to - half..to,
        length - end..length,
    ]
}

/// Leaves out empty matches: a cut can't hide those.
fn matches_in_chars<'a>(
    pattern: &'a Regex,
    text: &'a str,
) -> impl Iterator<Item = Range<usize>> + 'a {
    let mut byte = 0;
    let mut char = 0;
    let mut char_at = move |index: usize| {
        char += text[byte..index].chars().count();
        byte = index;
        char
    };
    pattern
        .find_iter(text)
        .filter(|found| !found.is_empty())
        .map(move |found| char_at(found.start())..char_at(found.end()))
}

fn cut_marker(chars: usize, matches: usize) -> String {
    if matches == 0 {
        format!("[... {chars} chars ...]")
    } else {
        format!("[... {chars} chars and {matches} matches ...]")
    }
}

# trunc - Vision

**Smart truncation for pipe output.**

`trunc` is a pipe destination that intelligently shortens command output. It combines head, tail, and grep into a single tool optimized for when you need to see "just enough" of a command's output without being overwhelmed.

It treats stdin as arbitrary command output: lines are split on newlines, and invalid UTF-8 is decoded lossily so unexpected bytes do not fail the pipeline.

## Primary Use Case

AI agents need to read command output, but long outputs waste context tokens and obscure important information. `trunc` gives them exactly what they need:

- The beginning (often contains headers, initial state, or early errors)
- The end (often contains final results, summaries, or recent errors)
- Optionally: specific matches from the middle (when looking for something specific)

## Core Behavior

### Line Truncation

Long lines are truncated to show the first 100 and last 100 characters, with a marker showing how many characters were removed:

```
<first 100 chars>[... 500 chars ...]<last 100 chars>
```

A line that matches the pattern always shows a match: when the ends would hide one, half of their characters go to the first match they don't show, and markers count any more that are hidden (`[... 900 chars and 2 matches ...]`).

Lines are only truncated when the result would be strictly shorter than the original (accounting for the marker length). Use `-w 0` to disable.

### Default Mode (No Pattern)

```
$ some-long-command | trunc
```

Shows:

1. First 30 lines
2. `[... 40 lines truncated ...]`
3. Last 30 lines

If the input is 60 lines or fewer, output is unchanged (no truncation marker).

### Interruption Behavior

If `trunc` is interrupted by `SIGINT` or `SIGTERM` after it has already received more than `first + last` lines, it finalizes from the data received so far:

1. Any already-streamed head or match output stays visible
2. An end marker is emitted that explicitly says the output was interrupted
3. The current tail buffer is flushed

Example:

```
<first F lines>
[... 80 lines truncated, interrupted ...]
<last L lines received before interruption>
```

If the stream is interrupted before enough lines arrive to require truncation, output is just the lines received so far with no marker.

### Pattern Mode

```
$ some-long-command | trunc "error"
```

Shows:

1. First 30 lines
2. `[... 36 lines truncated, match 1 shown ...]`
3. First 3 matches from the middle, each with 3 lines of context on either side
4. `[... 412 lines and 54 matches truncated, match 58 shown ...]` transition to recent matches
5. Last 3 matches from the middle, each with 3 lines of context
6. `[... 48 lines truncated ...]` before the tail
7. Last 30 lines

Pattern matches follow head/tail philosophy: show first N and last M matches, elide the middle. Early matches stream immediately; recent matches are buffered until EOF/interruption, like tail lines. When all matches fit (≤ match-first + match-last), they're all shown with no elision. Streaming a match early means it can turn out to be in the tail: the rest of the tail then follows it, after a marker that says it goes back. When 0 matches found: `[... 980 lines truncated, 0 matches found ...]`

## Output Size Guarantees

With defaults, output size is bounded. The marker format is longer than before (e.g. `[... 500 chars ...]` instead of `[...]`), but total output remains small:

| Mode | Max Lines | Notes |
| --- | --- | --- |
| Default | 61 | 30 first + 1 marker + 30 last |
| Pattern | ~109 | 30 first + 6×(1 marker + 7 context) + 1 end marker + 30 last |

These bounds apply to the portion of the stream actually received. If the input is interrupted early, `trunc` finalizes from the data seen so far rather than assuming more input will arrive.

## Design Principles

1. **Fast and simple.** Single binary, minimal dependencies, streams input.
2. **Streaming output.** First lines appear immediately; early matches stream as found. Recent matches and tail lines wait for EOF or interruption-triggered finalization.
3. **Predictable output size.** The user can calculate max output before running, and interruption still stays bounded by the data received so far.
4. **Zero config for common case.** Defaults are sensible; options are rare.
5. **Grep-compatible patterns.** Regex syntax should feel familiar.

## Non-Goals

- Colorization or formatting (pipe to another tool if needed)
- File watching or tailing (use `tail -f`)
- Complex query languages (use `awk` or `jq`)

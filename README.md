# trunc

Smart truncation for pipe output. Like `head` + `tail` with optional pattern matching.

**Site:** https://trunc.maxeonyx.com

`trunc` accepts arbitrary piped bytes. It splits stdin on newlines and lossily decodes invalid UTF-8 so unexpected output does not fail the pipeline. It ends the last line with a newline if the input did not.

## Install

### Pre-built binaries

Download a pre-built binary from https://trunc.maxeonyx.com or browse the GitHub Releases at https://github.com/maxeonyx/trunc/releases/latest.

Available binaries:

- Linux x86_64: `trunc-x86_64-linux`
- Windows x86_64: `trunc-x86_64-windows.exe`

On Unix, make the downloaded binary executable and put it on your `PATH`.

### cargo install

This project is not currently published to crates.io, so `cargo install trunc` is not available for this repo.

### Build from source

```bash
git clone git@github.com:maxeonyx/trunc.git
cd trunc
cargo build --release
```

## Usage

### Basic truncation

Show first 30 and last 30 lines:

```bash
some-command | trunc
```

Output:

```
line 1
...
line 30
[... 40 lines truncated ...]
line 71
...
line 100
```

### Custom line counts

```bash
some-command | trunc -f 5 -l 5    # 5 lines at start and end
some-command | trunc -f 20        # 20 at start, default 30 at end
some-command | trunc -l 3         # default 30 at start, 3 at end
some-command | trunc --first 5 --last 5  # long form
some-command | trunc --head 5 --tail 5   # aliases for head/tail fans
```

### Pattern mode

Show matches from the middle with context:

```bash
some-command | trunc "error"
some-command | trunc "(?i)error|warning"  # Rust regex syntax, not grep's
```

Output:

```
line 1
...
line 30
[... 11 lines truncated, match 1 shown ...]
line 42
line 43
line 44
line 45: error occurred here
line 46
line 47
line 48
[... 22 lines truncated ...]
line 71
...
line 100
```

Early matches are shown as they arrive, before `trunc` can know that the input is about to end. If one turns out to be among the last lines, the rest of those lines follow it, and a marker says so:

```
line 30
[... 59 lines truncated, match 1 shown ...]
line 90
...
line 93: error occurred here
...
line 96
[... the other 23 of the last 30 lines, going back to line 71 ...]
line 71
...
line 89
line 97
...
line 100
```

### Pattern mode options

```bash
trunc -m 10 "error"      # show first and last 10 matches (default: 3 each)
trunc -C 5 "error"       # 5 lines of context per match (default: 3)
trunc -C 0 "error"       # no context, just matching lines
```

### Line truncation

Long lines (>200 chars) are automatically truncated when that makes them shorter:

```bash
some-command | trunc           # first/last 100 chars per line
some-command | trunc -w 50     # first/last 50 chars per line
some-command | trunc -w 0      # disable line truncation
```

Output for long lines:

```
<first 100 chars>[... 500 chars ...]<last 100 chars>
```

When that would hide a match of the pattern, the same 200 chars go 50 to each end of the line and 100 around the first match the ends don't show, and a marker counts any more matches that start in what it hides:

```
<first 50 chars>[... 300 chars ...]<100 chars around the match>[... 900 chars and 2 matches ...]<last 50 chars>
```

A match longer than its 100 chars shows its first and last 50.

### Interrupted pipelines

If `trunc` receives `SIGINT` or `SIGTERM`, it flushes the tail buffer before exiting so you still see the most recent lines received:

```text
<already streamed output>
[... 48 lines truncated, interrupted ...]
<last lines received before interruption>
```

If the input is interrupted before it grows beyond `first + last`, `trunc` just outputs what it has received so far with no marker.

## Output Size Guarantees

With defaults, output is bounded to predictable sizes:

| Mode | Max Lines | Notes |
| --- | --- | --- |
| Default | 61 | 30 first + 1 marker + 30 last |
| Pattern | ~109 | 30 first + 6×(1 marker + 7-line match group) + 1 end marker + 30 last |

These bounds apply to the portion of the stream actually received. If the producer is interrupted, `trunc` finalizes from the data seen so far.

## Why?

Built for AI agents that need to read command output without wasting context tokens. Predictable output size, zero configuration for the common case.

## License

MIT

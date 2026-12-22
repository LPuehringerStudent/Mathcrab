# Benchmarking

`mathcrab-bench` times every Mathcrab subsystem and compares runs.

```bash
# Full run with a JSON report
cargo run --release -p mathcrab-bench -- --json before.json
# After a change: print the delta and speedup of every benchmark
cargo run --release -p mathcrab-bench -- --compare before.json
# One area only
cargo run --release -p mathcrab-bench -- --filter linalg --filter ode
```

`--list` prints all names and `--help` all options. `--quick` only checks that
the benchmarks still run; its timings are not meaningful.

## Method

- **Samples.** Each benchmark takes `--warmup` untimed and `--iters` timed
  samples. An operation faster than 1 ms is repeated until a sample lasts about
  1 ms; the report stores this count as `batch` and gives per-operation times.
  Percentiles therefore describe samples, not single operations. With fewer than
  100 samples, p99 is the slowest sample.
- **Comparison.** `--compare` uses medians and flags slowdowns above 5%. It does
  not change the exit code. Runs differing in CPU, compiler or profile get a
  warning.
- **Errors.** A benchmark whose calculation fails is reported as `FAILED` and
  the exit code is 1.
- **Memory.** Peak RSS (Linux) is reset before each benchmark, but memory the
  allocator kept from earlier ones still counts. Use `--filter` to measure one
  benchmark alone. Process-spawn benchmarks have no RSS value.
- **Cold starts.** `startup/cli_*_cold` evicts the CLI binary and the worksheet
  from the page cache before each spawn. Shared system libraries stay cached.
  These benchmarks exist on Linux only and need GNU `dd`.
- **Application start.** `startup/app_new` constructs `MathcrabApp`, including
  loading and evaluating the worksheet. `startup/app_first_frame` is the CPU
  part of the first frame. Window creation and GPU work are not measured.

For stable numbers, close other programs and check `load_average_1m` in the
report before trusting a small difference.

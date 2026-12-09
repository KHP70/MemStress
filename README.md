# Memory Stress Test

A modern native Windows GUI app (Rust + egui/eframe) that stress tests your
free RAM. Each worker thread allocates memory, continuously writes and
verifies data patterns, and reports throughput and bit errors.

![layout](docs/layout.png)

## Features

- **Multi-threaded**: 1–32 worker threads for parallel memory pressure
- **Free-RAM targeting**: allocate any percentage (1–95%) of currently
  available memory — safe by default
- **4 test patterns**: incrementing, 0xDEADBEEF constant, alternating
  all-1s/all-0s, walking one-bit
- **Write + verify**: every pass writes the pattern over the entire buffer,
  then reads it back and compares — detects bit flips from unstable RAM,
  bad overclocks, or faulty DIMMs
- **Graceful OOM handling**: memory is reserved in 64 MiB chunks with
  `try_reserve`, so running out of memory never crashes the app
- **Live stats**: per-worker allocation, pass count, errors, GB/s
  throughput, plus live system RAM/free meters
- **No console window** in release builds (Windows subsystem = windows)

## Build & run

```powershell
cargo build --release
target\release\memstress.exe
```

Or simply `cargo run --release`.

## Interpreting results

- **Errors: 0** after a long run — memory is stable.
- **Errors > 0** — your RAM (or CPU memory controller / overclock / XMP /
  EXPO settings) is unreliable. Run memtest86+ or TestMem5 to confirm.
- **OOM warnings** — the machine genuinely ran out of free memory while
  other apps claimed it; lower the percentage or close apps.

## Notes

This is a *userspace* test — it cannot find errors in memory already owned
by the kernel or in pages the OS never gives out. For exhaustive hardware
validation, combine it with memtest86+ (bootable) or TestMem5 (in-Windows).

## Crates

- `eframe` / `egui` — immediate-mode GPU-accelerated GUI
- `sysinfo` — cross-platform system memory statistics
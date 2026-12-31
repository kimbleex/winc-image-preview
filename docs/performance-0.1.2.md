# Image Preview 0.1.2 performance measurements

The 0.1.2 implementation adds integer downsampling, reusable weights for fractional scaling, an opaque RGB sampling path, compact RGB image storage, direct floating-point tone mapping into 8-bit pixels, and cancellation inside the HEIF decoder.

Measurements were collected locally on December 31, 2026 using an Apple M5 with 10 CPU cores and 24 GiB of memory, running macOS arm64. Both executables used the locked dependencies and the release profile. The baseline was 0.1.1 at commit `a334abcf1a5b563e70606a0f4599c7749119aec1`.

For each scaling scenario, five fresh plugin processes opened the same image. Each process rendered the complete destination image five times through `rgbaFile` tiles up to 512 × 512 pixels. Results below are the median of the five per-process median times. Tile timing includes request/reply transport, rendering, and writing the pixels to the host-provided file. Creating and reading the target file were outside the timed interval.

| Scenario | 0.1.1 | 0.1.2 implementation | Change |
| --- | ---: | ---: | ---: |
| AVIF 3840 × 2160 → 1280 × 720 | 12.59 ms | 7.35 ms | 42% lower rendering time |
| AVIF 5120 × 2880 → 1280 × 720 | 19.90 ms | 10.80 ms | 46% lower rendering time |
| HEIC 8192 × 6144 → 1024 × 768 | 57.29 ms | 25.19 ms | 56% lower rendering time |
| HEIC 8192 × 6144 → 1280 × 960 | 73.90 ms | 47.77 ms | 35% lower rendering time |
| AVIF 4224 × 3187 → 1280 × 966 | 30.06 ms | 19.63 ms | 35% lower rendering time |
| RGB HDR 4096 × 2048 → 1280 × 640 | 18.42 ms | 11.49 ms | 38% lower rendering time |
| RGB HDR scenario, peak plugin RSS | 260.52 MiB | 125.31 MiB | 52% lower peak RSS |
| 8192 × 6144 opaque image, retained pixel allocation | 192 MiB | 144 MiB | 25% smaller pixel allocation |
| HEIC decode cancellation, response after cancellation | 64.39 ms | 1.07 ms | 98% lower cancellation latency |

AVIF measurements used real local project assets. The HEIC sample was `tests/data/red-50mp.heic`. The HDR sample was a synthetic 4096 × 2048 Radiance RGBE image containing the repeated pixel `[220, 100, 50, 129]`. The dimensions, color depth, codec, and image content affect results. These measurements cover the plugin process on this machine. Host application and GPU memory are outside the measurement.

Peak RSS came from the child process's `getrusage` statistics. The retained HEIC pixel allocation was checked with `vmmap -summary`. macOS retained freed allocator pages, so the HEIC process RSS stayed around 207–208 MiB even after its live pixel allocation fell to 144 MiB.

Cancellation latency is the median of seven fresh processes per executable. Each process opened a small HEIC, started replacing it with the 50 MP HEIC, and received `$/cancelRequest` 10 ms after the replacement request. Timing starts when cancellation is sent and ends when the cancelled reply arrives.

RGB packing adds work to initial decoding. In the 50 MP HEIC integer-scaling scenario, layout time increased from 77.50 ms to 95.10 ms. The corresponding 4K AVIF measurement increased from 24.38 ms to 26.74 ms. RGB HDR layout time was 102.10 ms before and 101.33 ms after the change.

All six measured scenarios produced matching tile hashes between the executables. The simplified opaque floating-point sampler can differ from the previous implementation by one 8-bit channel level at rounding boundaries. Transparent sampling is checked against the original alpha-weighted reference, including hidden colors and tile boundaries.

Local validation completed successfully with these commands.

```sh
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo test --locked --release
cargo build --locked --release
python3 -B tests/protocol.py target/release/winc-image-preview
git diff --check
```

The 10 Rust tests cover the supported decoder fixtures, Netpbm sample values, malformed input and size limits, floating-point tone mapping and alpha with special values, cancelled reads, RGB packing, integer accumulation without overflow, scaling against the original reference, and tile-edge alignment.

The six executable protocol scenarios cover both RGBA transports, 48 MP and 50 MP HEIC rendering, cache exhaustion and recovery, view release, tab closure, successful and failed snapshot replacement, host limits, and cancellation followed by rendering the preserved snapshot and completing another replacement.

The protocol cancellation regression queues the replacement and cancellation together to avoid depending on test-process scheduling. The separate timed measurement above exercises a decode already in progress. Decoder-internal cancellation is connected for AVIF, HEIC, and HEIF. Other formats check cancellation at decoder boundaries and during the applicable pixel conversion and rendering loops.

GitHub Actions run `52893879770` completed successfully for all six targets on December 31, 2026. The packages were built from source commit `00f8339e621c9c372d004ed4c517513d0ead34e9`. Linux arm64/x64, Windows arm64/x64, and macOS x64 each passed the 10 Rust tests and all six executable protocol scenarios in CI. The macOS arm64 package was cross-compiled on an Intel runner, then downloaded and passed all six protocol scenarios locally on Apple Silicon. The same source passed the 10 release-mode Rust tests locally.

All six downloaded ZIPs passed archive integrity, expected file contents, bundled license checks, and executable architecture verification. Unix packages retain executable permissions. The plugin manifest pins each release ZIP by its measured size and SHA-256. Winc's manifest checker reported zero errors and zero warnings.

[Six-platform build and test run](https://github.com/kimbleex/winc-image-preview/actions/runs/52893879770)

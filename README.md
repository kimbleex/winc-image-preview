# Image Preview for Winc

Open AVIF, HEIC, HEIF, JPEG XL, PSD, ICNS, TGA, QOI, DDS, EXR, HDR and Netpbm files in Winc's native zoomable document view. All decoding runs locally.

[English guide](plugins/image-preview/README.md) · [简体中文](plugins/image-preview/README.zh-CN.md)

![Winc 0.4.0 displaying a 720 × 360 AVIF file in a document tab](docs/avif-preview.png)

## Install

In Winc 0.4.0 or later, open Settings → Plugins → Add plugin, choose Git, and enter `https://github.com/kimbleex/winc-image-preview`. Enable Image Preview and approve its executable. Winc downloads the matching release binary and verifies its size and SHA-256.

## Development

Use stable Rust and Python 3.10 or later. Python drives the protocol smoke test.

```sh
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --locked --release
python3 tests/protocol.py target/release/winc-image-preview
winc plugin check plugins/image-preview
```

On Windows append `.exe` to the executable path. The protocol test talks to the compiled program over stdin and stdout, exercises AVIF and 48 MP / 50 MP HEIC snapshots, and verifies both tile transports, cache exhaustion, view release, tab closure, snapshot replacement, cancellation and host limits. Test fixtures are synthetic. The large HEIC fixtures were generated from `tests/data/red.heic` with macOS `sips --resampleHeightWidth 6048 8064` and `sips --resampleHeightWidth 6144 8192`. The cache boundary test holds 128 Mi decoded pixels. Opaque images use three bytes per pixel, and images with transparency use four.

## Publishing

GitHub Actions builds one ZIP for each platform and architecture. Publish the six artifacts as a GitHub Release, update `main.binaries` in the plugin manifest with their URLs, sizes and SHA-256 digests, then submit the resulting commit to Winc Registry.

## License

MIT. See the [third-party notices](plugins/image-preview/THIRD_PARTY_NOTICES.txt) for dependencies.

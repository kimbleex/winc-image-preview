# Image Preview

[简体中文](README.zh-CN.md)

View additional image formats in Winc. Open a file to see its preview in a dedicated tab. The tab title includes the original dimensions. Winc handles zooming and scrolling, and the viewer preserves transparency when resampling.

## Installation

Requires Winc 0.4.0 or later on macOS, Windows or Linux, running on arm64 or x64. In Settings → Plugins → Add plugin, install from the Git repository `https://github.com/kimbleex/winc-image-preview`. Enable Image Preview and approve its program. Use **Open With** on a file or tab to switch viewers.

## Supported files

| File extensions | What opens |
| --- | --- |
| .avif, .heic, .heif | Primary still image, including AV1 and HEVC photos |
| .jxl | First JPEG XL frame |
| .psd | Merged Photoshop preview, 8/16-bit RGB, RGBA or grayscale with raw or RLE compression |
| .icns | Largest decodable icon |
| .qoi, .tga | Quite OK Image and Targa |
| .dds | Top mip level of DXT1, DXT3 and DXT5 textures, including corresponding DX10 formats |
| .exr, .hdr | RGB OpenEXR and Radiance with highlights compressed for SDR viewing |
| .pbm, .pgm, .ppm, .pam, .pnm | Netpbm images |

This is a read-only file viewer. Markdown inline images use Winc's built-in renderer. The viewer accepts files up to 256 MiB, images up to 32,768 pixels per side and 67,108,864 pixels in total, and caches up to 134,217,728 decoded pixels per process. Opaque images use RGB storage at three bytes per pixel, and images with transparency use RGBA at four bytes per pixel. The pixel budgets accommodate 48 MP and 50 MP photos, including two open at once. Winc and individual decoders may impose lower limits.

## Permissions and data

The only requested permission is starting the bundled viewer. Winc supplies a temporary local snapshot of each opened file, including files accessed over SSH. The viewer decodes it locally, keeps pixels in memory and returns visible RGBA tiles over the plugin protocol or through Winc-provided temporary files. It releases the image when Winc releases the view or closes the tab. Original files stay read-only. The viewer stores no persistent data and sends no data to external services.

The executable includes its codecs. Winc downloads the platform ZIP from this repository's GitHub Release at installation and checks its size and SHA-256. See LICENSE and THIRD_PARTY_NOTICES.txt for licenses.

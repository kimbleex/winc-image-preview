use std::io::Cursor;
use std::path::Path;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, RgbaImage};
use jxl_oxide::integration::JxlDecoder;
use winc_plugin::{Cancel, Fault, RpcError};
use zune_psd::PSDDecoder;
use zune_psd::zune_core::{
    bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions, result::DecodingResult,
};

use crate::pixels::Image;

const MAX_BYTES: u64 = 384 << 20;

pub struct Limits {
    pixels: u64,
    side: u32,
}

impl Limits {
    pub fn new(available: u64, side: u32) -> Self {
        Self {
            pixels: available.min(64 << 20),
            side,
        }
    }

    fn check(&self, width: u32, height: u32) -> Result<(), Fault> {
        let pixels = u64::from(width) * u64::from(height);
        if pixels == 0 || pixels > self.pixels || width.max(height) > self.side {
            return Err(Fault::Limit);
        }
        Ok(())
    }

    pub fn read(&self, path: &Path, bytes: &[u8], cancel: &Cancel) -> Result<Image, RpcError> {
        cancel.check()?;
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .ok_or(Fault::Invalid)?
            .to_ascii_lowercase();
        let image = match ext.as_str() {
            "avif" | "heic" | "heif" => self.heif(bytes, cancel)?,
            "psd" => self.photoshop(bytes, cancel)?,
            "icns" => self.icon(bytes, cancel)?,
            "jxl" => self.raster(
                JxlDecoder::new(Cursor::new(bytes)).map_err(image_error)?,
                cancel,
            )?,
            _ => {
                let format = ImageFormat::from_extension(&ext).ok_or(Fault::Invalid)?;
                let decoder = ImageReader::with_format(Cursor::new(bytes), format)
                    .into_decoder()
                    .map_err(image_error)?;
                self.raster(decoder, cancel)?
            }
        };
        self.check(image.width(), image.height())?;
        cancel.check()?;
        Ok(image)
    }

    fn heif(&self, bytes: &[u8], cancel: &Cancel) -> Result<Image, RpcError> {
        let info = heifer::read_info(bytes).map_err(|_| Fault::Failed)?;
        self.check(info.width, info.height)?;
        cancel.check()?;
        let options = heifer::Options::new()
            .with_max_pixels(self.pixels)
            .with_max_memory_bytes(MAX_BYTES)
            .with_max_threads(2)
            .with_fallback_to_coded_color(true);
        let image = heif_decode(bytes, &options, cancel)?;
        let rgba =
            RgbaImage::from_raw(image.width, image.height, image.data).ok_or(Fault::Failed)?;
        if image.has_alpha {
            Image::from_rgba(rgba, cancel)
        } else {
            Image::from_opaque_rgba(rgba, cancel)
        }
    }

    fn raster(&self, mut decoder: impl ImageDecoder, cancel: &Cancel) -> Result<Image, RpcError> {
        let (width, height) = decoder.dimensions();
        self.check(width, height)?;
        if decoder.total_bytes() > MAX_BYTES {
            return Err(Fault::Limit.into());
        }
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(self.side);
        limits.max_image_height = Some(self.side);
        limits.max_alloc = Some(MAX_BYTES);
        decoder.set_limits(limits).map_err(image_error)?;
        cancel.check()?;
        let image = DynamicImage::from_decoder(decoder).map_err(image_error)?;
        cancel.check()?;
        let image = match image {
            DynamicImage::ImageRgb32F(rgb) => {
                // Map linear RGB directly into RGB8 without a full RGBA32F copy.
                let mut output = image::RgbImage::new(width, height);
                for (source, target) in rgb.rows().zip(output.rows_mut()) {
                    cancel.check()?;
                    for (pixel, target) in source.zip(target) {
                        *target = image::Rgb(pixel.0.map(tone_map));
                    }
                }
                DynamicImage::ImageRgb8(output)
            }
            DynamicImage::ImageRgba32F(rgba) => {
                let mut output = RgbaImage::new(width, height);
                for (source, target) in rgba.rows().zip(output.rows_mut()) {
                    cancel.check()?;
                    for (pixel, target) in source.zip(target) {
                        let [r, g, b, a] = pixel.0;
                        *target =
                            image::Rgba([tone_map(r), tone_map(g), tone_map(b), float_byte(a)]);
                    }
                }
                DynamicImage::ImageRgba8(output)
            }
            image => image,
        };
        Image::from_dynamic(image, cancel)
    }

    fn photoshop(&self, bytes: &[u8], cancel: &Cancel) -> Result<Image, RpcError> {
        let options = DecoderOptions::new_safe()
            .set_max_width(self.side as usize)
            .set_max_height(self.side as usize);
        let mut decoder = PSDDecoder::new_with_options(ZCursor::new(bytes), options);
        decoder.decode_headers().map_err(|_| Fault::Failed)?;
        let (width, height) = decoder.dimensions().ok_or(Fault::Failed)?;
        let (width, height) = (width as u32, height as u32);
        self.check(width, height)?;
        let color = decoder.colorspace().ok_or(Fault::Failed)?;
        if !matches!(color, ColorSpace::Luma | ColorSpace::RGB | ColorSpace::RGBA) {
            return Err(Fault::Failed.into());
        }
        cancel.check()?;
        let data = match decoder.decode().map_err(|_| Fault::Failed)? {
            DecodingResult::U8(data) => data,
            DecodingResult::U16(data) => data.into_iter().map(|v| (v >> 8) as u8).collect(),
            _ => return Err(Fault::Failed.into()),
        };
        let image = match color {
            ColorSpace::Luma => {
                image::GrayImage::from_raw(width, height, data).map(DynamicImage::ImageLuma8)
            }
            ColorSpace::RGB => {
                image::RgbImage::from_raw(width, height, data).map(DynamicImage::ImageRgb8)
            }
            _ => RgbaImage::from_raw(width, height, data).map(DynamicImage::ImageRgba8),
        };
        Image::from_dynamic(image.ok_or(Fault::Failed)?, cancel)
    }

    fn icon(&self, bytes: &[u8], cancel: &Cancel) -> Result<Image, RpcError> {
        // Bound each element before the ICNS reader allocates its declared length.
        let mut rest = bytes.get(8..).ok_or(Fault::Failed)?;
        let mut count = 0;
        while !rest.is_empty() {
            let length = rest.get(4..8).ok_or(Fault::Failed)?;
            let length = u32::from_be_bytes(length.try_into().map_err(|_| Fault::Failed)?) as usize;
            count += 1;
            if length < 8 || count > 1024 {
                return Err(Fault::Failed.into());
            }
            rest = rest.get(length..).ok_or(Fault::Failed)?;
        }
        let family = icns::IconFamily::read(bytes).map_err(|_| Fault::Failed)?;
        let mut icons = family.available_icons();
        icons.sort_by_key(|icon| std::cmp::Reverse(icon.pixel_width()));
        for icon in icons {
            cancel.check()?;
            self.check(icon.pixel_width(), icon.pixel_height())?;
            if let Ok(bitmap) = family.get_icon_with_type(icon) {
                let rgba = bitmap.convert_to(icns::PixelFormat::RGBA);
                let image =
                    RgbaImage::from_raw(rgba.width(), rgba.height(), rgba.into_data().into_vec())
                        .ok_or(Fault::Failed)?;
                return Image::from_rgba(image, cancel);
            }
        }
        Err(Fault::Failed.into())
    }
}

// Bridge the host cancellation flag to the decoder while it is inside codec work.
// The completion channel also wakes the monitor immediately after short decodes.
fn heif_decode(
    bytes: &[u8],
    options: &heifer::Options,
    cancel: &Cancel,
) -> Result<heifer::Image<u8>, RpcError> {
    let control = heifer::DecodeControl::new();
    let result = thread::scope(|scope| {
        let (done, receiver) = mpsc::channel::<()>();
        let control_ref = &control;
        scope.spawn(move || {
            while let Err(mpsc::RecvTimeoutError::Timeout) =
                receiver.recv_timeout(Duration::from_millis(2))
            {
                if cancel.is_cancelled() {
                    control_ref.cancel();
                    break;
                }
            }
        });
        let result = heifer::decode_srgb_rgba8_with_control(bytes, options, &control);
        drop(done);
        result
    });
    cancel.check()?;
    result.map_err(|error| match error {
        heifer::Error::LimitExceeded(_) => Fault::Limit.into(),
        _ => Fault::Failed.into(),
    })
}

fn float_byte(value: f32) -> u8 {
    // Match image's float conversion, including NaN mapping to white.
    let clamped = if value < 1.0 { value.max(0.0) } else { 1.0 };
    (clamped * 255.0).round() as u8
}

fn tone_map(value: f32) -> u8 {
    let linear = value.max(0.0);
    float_byte((linear / (1.0 + linear)).powf(1.0 / 2.2))
}

fn image_error(error: image::ImageError) -> Fault {
    match error {
        image::ImageError::Limits(_) => Fault::Limit,
        _ => Fault::Failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(name: &str, bytes: &[u8]) -> RgbaImage {
        match Limits::new(1024, 32)
            .read(Path::new(name), bytes, &Cancel::default())
            .unwrap_or_else(|e| panic!("{name}: {e:?}"))
        {
            Image::Rgb(image) => DynamicImage::ImageRgb8(image).into_rgba8(),
            Image::Rgba(image) => image,
        }
    }

    #[test]
    fn still_images_decode_to_red_in_the_expected_dimensions() {
        for name in [
            "red.heic", "red.jxl", "red.icns", "red.tga", "red.qoi", "red.hdr", "red.exr",
            "red.psd", "red.dds",
        ] {
            let bytes = std::fs::read(Path::new("tests/data").join(name)).unwrap();
            let image = read(name, &bytes);
            assert_eq!(image.dimensions(), (16, 16), "{name}");
            let [r, g, b, a] = image.get_pixel(8, 8).0;
            assert!(r > g && r > b && a == 255, "{name}: {r} {g} {b} {a}");
        }
        assert_eq!(
            read("phone.HEIF", include_bytes!("../tests/data/red.heic")).dimensions(),
            (16, 16)
        );
    }

    #[test]
    fn netpbm_subtypes_keep_their_sample_values() {
        for (name, bytes, expected) in [
            ("a.pbm", &b"P1\n1 1\n1\n"[..], [0, 0, 0, 255]),
            ("a.pgm", b"P2\n1 1\n255\n42\n", [42, 42, 42, 255]),
            ("a.ppm", b"P3\n1 1\n255\n10 20 30\n", [10, 20, 30, 255]),
            ("a.pnm", b"P6\n1 1\n255\nabc", [97, 98, 99, 255]),
            (
                "a.pam",
                b"P7\nWIDTH 1\nHEIGHT 1\nDEPTH 3\nMAXVAL 255\nTUPLTYPE RGB\nENDHDR\nabc",
                [97, 98, 99, 255],
            ),
        ] {
            assert_eq!(read(name, bytes).get_pixel(0, 0).0, expected);
        }
    }

    #[test]
    fn rejects_over_budget_and_truncated_images() {
        let bytes = include_bytes!("../tests/data/alpha.avif");
        let cancel = Cancel::default();
        let path = Path::new("sample.AVIF");
        let limits = Limits::new(1, 16);
        assert_eq!(
            limits.read(path, bytes, &cancel).unwrap_err().code(),
            Fault::Limit.code()
        );
        assert!(limits.read(path, &bytes[..32], &cancel).is_err());
    }

    #[test]
    fn float_images_keep_tone_mapping_alpha_and_special_values() {
        let values = [
            0.0,
            -1.0,
            0.001,
            0.18,
            0.5,
            1.0,
            100.0,
            f32::INFINITY,
            f32::NAN,
        ];
        for has_alpha in [false, true] {
            let floats = image::Rgba32FImage::from_fn(values.len() as u32, 2, |x, y| {
                image::Rgba([values[x as usize], 0.25, 4.0, y as f32])
            });
            let source = if has_alpha {
                DynamicImage::ImageRgba32F(floats)
            } else {
                DynamicImage::ImageRgb32F(DynamicImage::ImageRgba32F(floats).into_rgb32f())
            };
            let mut bytes = Cursor::new(Vec::new());
            source.write_to(&mut bytes, ImageFormat::OpenExr).unwrap();
            // Calculate the previous result from the decoded float samples.
            let decoded =
                ImageReader::with_format(Cursor::new(bytes.get_ref()), ImageFormat::OpenExr)
                    .decode()
                    .unwrap();
            let mut expected = decoded.into_rgba32f();
            for pixel in expected.pixels_mut() {
                for value in &mut pixel.0[..3] {
                    let linear = value.max(0.0);
                    *value = (linear / (1.0 + linear)).powf(1.0 / 2.2);
                }
            }
            let expected = DynamicImage::ImageRgba32F(expected).into_rgba8();
            assert_eq!(read("float.exr", bytes.get_ref()), expected);
        }
    }

    #[test]
    fn cancelled_reads_do_not_decode_or_convert() {
        let cancel = Cancel::default();
        cancel.cancel();
        for (name, bytes) in [
            (
                "red.heic",
                include_bytes!("../tests/data/red.heic").as_slice(),
            ),
            (
                "red.exr",
                include_bytes!("../tests/data/red.exr").as_slice(),
            ),
            (
                "red.psd",
                include_bytes!("../tests/data/red.psd").as_slice(),
            ),
        ] {
            let error = Limits::new(1024, 32)
                .read(Path::new(name), bytes, &cancel)
                .unwrap_err();
            assert_eq!(error.code(), Fault::Cancelled.code());
        }
    }

    #[test]
    fn photo_dimensions_respect_image_cache_and_side_limits() {
        let limits = Limits::new(128 << 20, 32_768);
        assert!(limits.check(8064, 6048).is_ok());
        assert!(limits.check(8192, 6144).is_ok());
        assert!(limits.check(8192, 8192).is_ok());
        assert!(matches!(limits.check(8193, 8192), Err(Fault::Limit)));
        assert!(matches!(limits.check(32_769, 1), Err(Fault::Limit)));
        assert!(matches!(limits.check(0, 1), Err(Fault::Limit)));

        let occupied = 8064_u64 * 6048 * 2;
        let remaining = Limits::new((128 << 20) - occupied, 32_768);
        assert!(remaining.check(4032, 3024).is_ok());
        assert!(matches!(remaining.check(8064, 6048), Err(Fault::Limit)));
    }
}

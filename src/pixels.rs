use image::{DynamicImage, RgbImage, RgbaImage};
use winc_plugin::{Cancel, RpcError};

#[derive(Debug)]
pub enum Image {
    Rgb(RgbImage),
    Rgba(RgbaImage),
}

impl Image {
    pub fn from_dynamic(image: DynamicImage, cancel: &Cancel) -> Result<Self, RpcError> {
        if image.color().has_alpha() {
            Self::from_rgba(image.into_rgba8(), cancel)
        } else {
            cancel.check()?;
            Ok(Self::Rgb(image.into_rgb8()))
        }
    }

    pub fn from_rgba(image: RgbaImage, cancel: &Cancel) -> Result<Self, RpcError> {
        for row in image.rows() {
            cancel.check()?;
            if row.into_iter().any(|pixel| pixel[3] != 255) {
                return Ok(Self::Rgba(image));
            }
        }
        Self::from_opaque_rgba(image, cancel)
    }

    pub fn from_opaque_rgba(image: RgbaImage, cancel: &Cancel) -> Result<Self, RpcError> {
        let (width, height) = image.dimensions();
        let mut data = image.into_raw();
        // Pack in place so stripping alpha does not allocate another full image.
        for row in 0..height as usize {
            cancel.check()?;
            let row_start = row * width as usize;
            let groups = width as usize / 4;
            for group in 0..groups {
                let pixel = row_start + group * 4;
                let [r0, g0, b0, _, r1, g1, b1, _, r2, g2, b2, _, r3, g3, b3, _] =
                    *data[pixel * 4..pixel * 4 + 16].first_chunk::<16>().unwrap();
                data[pixel * 3..pixel * 3 + 12]
                    .copy_from_slice(&[r0, g0, b0, r1, g1, b1, r2, g2, b2, r3, g3, b3]);
            }
            for column in groups * 4..width as usize {
                let pixel = row * width as usize + column;
                data.copy_within(pixel * 4..pixel * 4 + 3, pixel * 3);
            }
        }
        data.truncate(width as usize * height as usize * 3);
        data.shrink_to_fit();
        Ok(Self::Rgb(RgbImage::from_raw(width, height, data).unwrap()))
    }

    pub fn dimensions(&self) -> (u32, u32) {
        match self {
            Self::Rgb(image) => image.dimensions(),
            Self::Rgba(image) => image.dimensions(),
        }
    }

    pub fn width(&self) -> u32 {
        self.dimensions().0
    }

    pub fn height(&self) -> u32 {
        self.dimensions().1
    }

    pub fn pixels(&self) -> u64 {
        u64::from(self.width()) * u64::from(self.height())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opaque_rgba_is_packed_and_transparent_pixels_are_preserved() {
        let rgba = RgbaImage::from_fn(37, 19, |x, y| {
            image::Rgba([x as u8, y as u8, (x + y) as u8, 255])
        });
        let Image::Rgb(rgb) = Image::from_rgba(rgba.clone(), &Cancel::default()).unwrap() else {
            panic!("opaque images should use RGB storage");
        };
        assert_eq!(rgb.as_raw().capacity(), 37 * 19 * 3);
        for (rgb, rgba) in rgb.pixels().zip(rgba.pixels()) {
            assert_eq!(rgb.0, rgba.0[..3]);
        }
        let mut transparent = rgba;
        transparent.get_pixel_mut(36, 18)[3] = 0;
        let Image::Rgba(actual) =
            Image::from_rgba(transparent.clone(), &Cancel::default()).unwrap()
        else {
            panic!("alpha must be retained");
        };
        assert_eq!(actual, transparent);
    }
}

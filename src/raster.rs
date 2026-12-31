use winc_plugin::{Cancel, RpcError};

use crate::pixels::Image;

// All footprints use page coordinates, including at tile boundaries.
struct Span {
    start: usize,
    weights: Vec<f64>,
    area: f64,
}

impl Span {
    fn new(index: u32, source: u32, target: u32) -> Self {
        let step = f64::from(source) / f64::from(target);
        let center = (f64::from(index) + 0.5) * step;
        let radius = step.max(1.0) / 2.0;
        let left = (center - radius).max(0.0);
        let right = (center + radius).min(f64::from(source));
        let start = left.floor() as usize;
        let weights = (start..right.ceil() as usize)
            .map(|i| right.min(i as f64 + 1.0) - left.max(i as f64))
            .collect();
        Self {
            start,
            weights,
            area: right - left,
        }
    }
}

/// Winc validates the tile bounds through TileRequest before rendering.
pub fn tile(
    image: &Image,
    size: [u32; 2],
    rect: [u32; 4],
    cancel: &Cancel,
) -> Result<Vec<u8>, RpcError> {
    match image {
        Image::Rgb(rgb) => render::<3>(rgb.as_raw(), image.dimensions(), size, rect, cancel),
        Image::Rgba(rgba) => render::<4>(rgba.as_raw(), image.dimensions(), size, rect, cancel),
    }
}

fn render<const CHANNELS: usize>(
    data: &[u8],
    dimensions: (u32, u32),
    size: [u32; 2],
    rect: [u32; 4],
    cancel: &Cancel,
) -> Result<Vec<u8>, RpcError> {
    let (source_width, source_height) = dimensions;
    let [x, y, width, height] = rect;
    let mut out = Vec::with_capacity(width as usize * height as usize * 4);
    if size == [source_width, source_height] {
        for row in y..y + height {
            cancel.check()?;
            let offset = (row as usize * source_width as usize + x as usize) * CHANNELS;
            let pixels = &data[offset..offset + width as usize * CHANNELS];
            if CHANNELS == 4 {
                out.extend_from_slice(pixels);
            } else {
                for pixel in pixels.as_chunks::<CHANNELS>().0.iter() {
                    out.extend_from_slice(&[pixel[0], pixel[1], pixel[2], 255]);
                }
            }
        }
    } else if source_width.is_multiple_of(size[0]) && source_height.is_multiple_of(size[1]) {
        integer_scale::<CHANNELS>(data, source_width, size, rect, cancel, &mut out)?;
    } else {
        weighted_scale::<CHANNELS>(data, dimensions, size, rect, cancel, &mut out)?;
    }
    Ok(out)
}

fn integer_scale<const CHANNELS: usize>(
    data: &[u8],
    source_width: u32,
    size: [u32; 2],
    rect: [u32; 4],
    cancel: &Cancel,
    out: &mut Vec<u8>,
) -> Result<(), RpcError> {
    // The source height follows from the slice length. u64 also covers a whole
    // 64 Mi-pixel image reduced to one alpha-weighted pixel.
    let source_height = data.len() / CHANNELS / source_width as usize;
    let dx = source_width as usize / size[0] as usize;
    let dy = source_height / size[1] as usize;
    let area = (dx * dy) as u64;
    let [x, y, width, height] = rect;
    let mut sums = vec![[0_u64; 4]; width as usize];
    for row in y..y + height {
        sums.fill([0; 4]);
        for source_row in row as usize * dy..(row as usize + 1) * dy {
            cancel.check()?;
            let start = (source_row * source_width as usize + x as usize * dx) * CHANNELS;
            let pixels = &data[start..start + width as usize * dx * CHANNELS];
            for (sum, block) in sums.iter_mut().zip(pixels.chunks_exact(dx * CHANNELS)) {
                for pixel in block.as_chunks::<CHANNELS>().0 {
                    let alpha = if CHANNELS == 4 {
                        u64::from(pixel[3])
                    } else {
                        1
                    };
                    for (channel, &value) in sum[..3].iter_mut().zip(pixel) {
                        *channel += u64::from(value) * alpha;
                    }
                    if CHANNELS == 4 {
                        sum[3] += alpha;
                    }
                }
            }
        }
        for &[r, g, b, alpha] in &sums {
            let divisor = if CHANNELS == 4 { alpha } else { area };
            if divisor == 0 {
                out.extend_from_slice(&[0; 4]);
                continue;
            }
            let [r, g, b] = [r, g, b].map(|sum| ((sum + divisor / 2) / divisor) as u8);
            let a = if CHANNELS == 4 {
                ((alpha + area / 2) / area) as u8
            } else {
                255
            };
            out.extend_from_slice(&[r, g, b, a]);
        }
    }
    Ok(())
}

fn weighted_scale<const CHANNELS: usize>(
    data: &[u8],
    dimensions: (u32, u32),
    size: [u32; 2],
    rect: [u32; 4],
    cancel: &Cancel,
    out: &mut Vec<u8>,
) -> Result<(), RpcError> {
    let (source_width, source_height) = dimensions;
    let [x, y, width, height] = rect;
    // Compute horizontal weights once per tile, instead of once per source row.
    let columns: Vec<_> = (x..x + width)
        .map(|index| Span::new(index, source_width, size[0]))
        .collect();
    let mut sums = vec![[0.0; 4]; width as usize];
    for row in y..y + height {
        sums.fill([0.0; 4]);
        let vertical = Span::new(row, source_height, size[1]);
        for (offset, &dy) in vertical.weights.iter().enumerate() {
            cancel.check()?;
            let row_start = (vertical.start + offset) * source_width as usize;
            for (sum, horizontal) in sums.iter_mut().zip(&columns) {
                let start = (row_start + horizontal.start) * CHANNELS;
                let pixels = &data[start..start + horizontal.weights.len() * CHANNELS];
                for (pixel, &dx) in pixels
                    .as_chunks::<CHANNELS>()
                    .0
                    .iter()
                    .zip(&horizontal.weights)
                {
                    let weight = if CHANNELS == 4 {
                        dx * dy * f64::from(pixel[3])
                    } else {
                        dx * dy
                    };
                    for (channel, &value) in sum[..3].iter_mut().zip(pixel) {
                        *channel += f64::from(value) * weight;
                    }
                    if CHANNELS == 4 {
                        sum[3] += weight;
                    }
                }
            }
        }
        for (&[r, g, b, alpha], horizontal) in sums.iter().zip(&columns) {
            let area = horizontal.area * vertical.area;
            let divisor = if CHANNELS == 4 { alpha } else { area };
            if divisor == 0.0 {
                out.extend_from_slice(&[0; 4]);
                continue;
            }
            let [r, g, b] = [r, g, b].map(|sum| (sum / divisor).round() as u8);
            let a = if CHANNELS == 4 {
                (alpha / area).round() as u8
            } else {
                255
            };
            out.extend_from_slice(&[r, g, b, a]);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::RgbaImage;

    #[test]
    fn scaling_skips_hidden_colors_and_keeps_tile_edges_aligned() {
        let image =
            Image::Rgba(RgbaImage::from_raw(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 0]).unwrap());
        let render =
            |width, x, w| tile(&image, [width, 1], [x, 0, w, 1], &Cancel::default()).unwrap();
        assert_eq!(render(1, 0, 1), [255, 0, 0, 128]);
        assert_eq!(render(4, 1, 2), [255, 0, 0, 191, 255, 0, 0, 64]);
        assert_eq!(render(7, 0, 7), [render(7, 0, 3), render(7, 3, 4)].concat());
    }

    // Keep the original floating-point sampler as an independent reference.
    fn reference(image: &RgbaImage, size: [u32; 2]) -> Vec<u8> {
        if size == [image.width(), image.height()] {
            return image.as_raw().clone();
        }
        let span = |index: u32, source: u32, target: u32| {
            let step = f64::from(source) / f64::from(target);
            let center = (f64::from(index) + 0.5) * step;
            let radius = step.max(1.0) / 2.0;
            (
                (center - radius).max(0.0),
                (center + radius).min(f64::from(source)),
            )
        };
        let mut result = Vec::new();
        for y in 0..size[1] {
            let (top, bottom) = span(y, image.height(), size[1]);
            for x in 0..size[0] {
                let (left, right) = span(x, image.width(), size[0]);
                let mut color = [0.0; 3];
                let mut alpha = 0.0;
                for row in top.floor() as u32..bottom.ceil() as u32 {
                    let dy = bottom.min(f64::from(row) + 1.0) - top.max(f64::from(row));
                    for column in left.floor() as u32..right.ceil() as u32 {
                        let dx = right.min(f64::from(column) + 1.0) - left.max(f64::from(column));
                        let pixel = image.get_pixel(column, row);
                        let weight = dx * dy * f64::from(pixel[3]);
                        alpha += weight;
                        for (sum, &value) in color.iter_mut().zip(&pixel.0) {
                            *sum += f64::from(value) * weight;
                        }
                    }
                }
                if alpha == 0.0 {
                    result.extend_from_slice(&[0; 4]);
                } else {
                    let area = (right - left) * (bottom - top);
                    let [r, g, b] = color.map(|sum| (sum / alpha).round() as u8);
                    result.extend_from_slice(&[r, g, b, (alpha / area).round() as u8]);
                }
            }
        }
        result
    }

    #[test]
    fn all_scaling_paths_match_reference_and_tile_boundaries() {
        let mut random = 7_u32;
        for (width, height) in [(1, 1), (2, 3), (7, 5), (12, 8), (129, 1), (1, 129)] {
            for opaque in [false, true] {
                let rgba = RgbaImage::from_fn(width, height, |_, _| {
                    let mut pixel = [0; 4];
                    for channel in &mut pixel {
                        random ^= random << 13;
                        random ^= random >> 17;
                        random ^= random << 5;
                        *channel = random as u8;
                    }
                    if opaque {
                        pixel[3] = 255;
                    }
                    image::Rgba(pixel)
                });
                let image = Image::from_rgba(rgba.clone(), &Cancel::default()).unwrap();
                for [w, h] in [[1, 1], [2, 1], [3, 2], [7, 4], [12, 8], [17, 19], [32, 24]] {
                    let actual = tile(&image, [w, h], [0, 0, w, h], &Cancel::default()).unwrap();
                    let expected = reference(&rgba, [w, h]);
                    for (actual, expected) in actual.iter().zip(expected) {
                        // Omitting the opaque alpha factor can change half-way
                        // rounding by one byte in floating-point arithmetic.
                        assert!(
                            actual.abs_diff(expected) <= u8::from(opaque),
                            "{width}x{height} -> {w}x{h}"
                        );
                    }
                    if w > 1 && h > 1 {
                        let x = w / 2;
                        let y = h / 2;
                        let part =
                            tile(&image, [w, h], [x, y, w - x, h - y], &Cancel::default()).unwrap();
                        let cropped: Vec<_> = actual
                            .chunks_exact(w as usize * 4)
                            .skip(y as usize)
                            .flat_map(|row| row[x as usize * 4..].iter().copied())
                            .collect();
                        assert_eq!(part, cropped);
                    }
                }
            }
        }
    }

    #[test]
    fn integer_reduction_handles_large_alpha_sums_and_cancellation() {
        let image = Image::Rgba(RgbaImage::from_pixel(512, 256, image::Rgba([255; 4])));
        assert_eq!(
            tile(&image, [1, 1], [0, 0, 1, 1], &Cancel::default()).unwrap(),
            [255; 4]
        );
        let cancel = Cancel::default();
        cancel.cancel();
        for size in [[512, 256], [1, 1], [7, 3], [1024, 512]] {
            let error = tile(&image, size, [0, 0, 1, 1], &cancel).unwrap_err();
            assert_eq!(error.code(), winc_plugin::Fault::Cancelled.code());
        }
        let invisible = Image::Rgba(RgbaImage::from_pixel(8, 8, image::Rgba([255, 1, 2, 0])));
        assert_eq!(
            tile(&invisible, [2, 2], [0, 0, 2, 2], &Cancel::default()).unwrap(),
            [0; 16]
        );
    }
}

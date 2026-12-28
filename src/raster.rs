use image::RgbaImage;
use winc_plugin::{Cancel, RpcError};

// A destination pixel covers a box in the source. At high zoom a one-pixel
// footprint interpolates adjacent samples instead of snapping to the nearest.
#[derive(Clone, Copy)]
struct Span {
    start: f64,
    end: f64,
}

impl Span {
    fn new(index: u32, source: u32, target: u32) -> Self {
        let step = f64::from(source) / f64::from(target);
        let center = (f64::from(index) + 0.5) * step;
        let radius = step.max(1.0) / 2.0;
        Self {
            start: (center - radius).max(0.0),
            end: (center + radius).min(f64::from(source)),
        }
    }

    fn samples(self) -> impl Iterator<Item = (usize, f64)> {
        (self.start.floor() as usize..self.end.ceil() as usize).map(move |index| {
            let left = index as f64;
            let weight = self.end.min(left + 1.0) - self.start.max(left);
            (index, weight)
        })
    }
}

fn sample(image: &RgbaImage, x: Span, y: Span) -> [u8; 4] {
    let mut color = [0.0; 3];
    let mut alpha = 0.0;
    for (row, dy) in y.samples() {
        for (column, dx) in x.samples() {
            let offset = 4 * (row * image.width() as usize + column);
            let pixel = &image.as_raw()[offset..offset + 4];
            let weight = dx * dy * f64::from(pixel[3]);
            alpha += weight;
            for (sum, &channel) in color.iter_mut().zip(pixel) {
                *sum += f64::from(channel) * weight;
            }
        }
    }
    if alpha == 0.0 {
        return [0; 4];
    }
    let area = (x.end - x.start) * (y.end - y.start);
    let [r, g, b] = color.map(|sum| (sum / alpha).round() as u8);
    [r, g, b, (alpha / area).round() as u8]
}

/// Winc validates the tile bounds through TileRequest before rendering.
/// Sampling uses page coordinates so adjacent tiles share the same scale.
pub fn tile(
    image: &RgbaImage,
    size: [u32; 2],
    rect: [u32; 4],
    cancel: &Cancel,
) -> Result<Vec<u8>, RpcError> {
    let [x, y, width, height] = rect;
    let mut out = Vec::with_capacity((width * height * 4) as usize);
    if size == [image.width(), image.height()] {
        for row in y..y + height {
            cancel.check()?;
            let offset = ((row * image.width() + x) * 4) as usize;
            out.extend_from_slice(&image.as_raw()[offset..offset + width as usize * 4]);
        }
        return Ok(out);
    }
    let columns: Vec<_> = (x..x + width)
        .map(|i| Span::new(i, image.width(), size[0]))
        .collect();
    for row in y..y + height {
        cancel.check()?;
        let vertical = Span::new(row, image.height(), size[1]);
        for &horizontal in &columns {
            out.extend_from_slice(&sample(image, horizontal, vertical));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaling_skips_hidden_colors_and_keeps_tile_edges_aligned() {
        let image = RgbaImage::from_raw(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 0]).unwrap();
        let render =
            |width, x, w| tile(&image, [width, 1], [x, 0, w, 1], &Cancel::default()).unwrap();
        assert_eq!(render(1, 0, 1), [255, 0, 0, 128]);
        assert_eq!(render(4, 1, 2), [255, 0, 0, 191, 255, 0, 0, 64]);
        assert_eq!(render(7, 0, 7), [render(7, 0, 3), render(7, 3, 4)].concat());
    }
}

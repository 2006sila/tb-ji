use std::{collections::VecDeque, fs::File, io::BufReader, path::Path, time::Duration};

use image::{
    codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder},
    imageops::{self, FilterType},
    AnimationDecoder, Frames, ImageDecoder, ImageFormat, ImageReader, Limits, RgbaImage,
};

use crate::{config::MAX_ASSET_BYTES, video::Frame, Result};

fn limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(256 * 1024 * 1024);
    limits
}

fn reader(path: &Path) -> Result<ImageReader<BufReader<File>>> {
    let file = File::open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > MAX_ASSET_BYTES {
        return Err("请选择小于 64 MiB 的本地图片文件".into());
    }
    let mut reader = ImageReader::new(BufReader::new(file)).with_guessed_format()?;
    if !matches!(
        reader.format(),
        Some(ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP | ImageFormat::Gif)
    ) {
        return Err("请选择 PNG、JPEG、WebP 或 GIF 图片".into());
    }
    reader.limits(limits());
    Ok(reader)
}

// Probe animation from headers, then keep only the decoder's working frames.
fn animation(path: &Path, format: ImageFormat) -> Result<Option<Frames<'static>>> {
    if format == ImageFormat::Jpeg {
        return Ok(None);
    }
    let file = BufReader::new(File::open(path)?);
    Ok(match format {
        ImageFormat::Gif => {
            let mut decoder = GifDecoder::new(file)?;
            decoder.set_limits(limits())?;
            Some(decoder.into_frames())
        }
        ImageFormat::WebP => {
            let mut decoder = WebPDecoder::new(file)?;
            decoder.set_limits(limits())?;
            decoder.has_animation().then(|| decoder.into_frames())
        }
        ImageFormat::Png => {
            let decoder = PngDecoder::with_limits(file, limits())?;
            if decoder.is_apng()? {
                Some(decoder.apng()?.into_frames())
            } else {
                None
            }
        }
        _ => unreachable!("reader validates the image format"),
    })
}

fn check_avatar_size((width, height): (u32, u32)) -> Result<()> {
    if width.min(height) < 64 || width.max(height) > width.min(height) * 4 {
        return Err("头像短边至少 64 像素，长宽比最多 4:1".into());
    }
    Ok(())
}

pub struct Avatar {
    frames: Frames<'static>,
    pts: i64,
}

impl Avatar {
    pub fn open(path: &Path, direct: bool, canvas: u32) -> Result<(Frame, Option<Self>)> {
        let reader = reader(path)?;
        if direct {
            if let Some(frames) = animation(path, reader.format().unwrap())? {
                let mut avatar = Self { frames, pts: 0 };
                let frame = avatar.next(canvas, Vec::new())?.ok_or("动图没有可用画面")?;
                return Ok((frame, Some(avatar)));
            }
        }
        let mut pixels = reader.decode()?.into_rgba8();
        if !direct {
            check_avatar_size(pixels.dimensions())?;
            // A transparent corner can coexist with an opaque key backdrop.
            remove_background(&mut pixels);
            if !has_transparency(&pixels) {
                return Err("图片没有可识别的透明或纯色背景，可勾选「保留原图」后重试".into());
            }
        }
        Ok((render(pixels, canvas, Vec::new(), 0, Duration::ZERO), None))
    }

    pub fn next(&mut self, canvas: u32, buffer: Vec<u8>) -> Result<Option<Frame>> {
        let Some(frame) = self.frames.next().transpose()? else {
            return Ok(None);
        };
        let (num, den) = frame.delay().numer_denom_ms();
        let delay = Duration::from_micros((u64::from(num) * 1000 / u64::from(den)).max(20_000));
        let pts = self.pts;
        self.pts = pts.saturating_add(delay.as_micros() as i64);
        Ok(Some(render(
            frame.into_buffer(),
            canvas,
            buffer,
            pts,
            delay,
        )))
    }
}

fn render(
    mut image: RgbaImage,
    canvas: u32,
    mut buffer: Vec<u8>,
    pts: i64,
    duration: Duration,
) -> Frame {
    for pixel in image.pixels_mut() {
        let [r, g, b, a] = pixel.0;
        let scale = |value| ((u16::from(value) * u16::from(a) + 127) / 255) as u8;
        pixel.0 = [scale(b), scale(g), scale(r), a];
    }
    let foot = (canvas * 616 + 320) / 640;
    let longest = image.width().max(image.height());
    let scale = |side: u32| ((side * foot + longest / 2) / longest).max(1);
    let resized = imageops::resize(
        &image,
        scale(image.width()),
        scale(image.height()),
        FilterType::Triangle,
    );
    let stride = canvas as usize * 4;
    let x = ((canvas - resized.width()) / 2) as usize * 4;
    let y = (foot - resized.height()) as usize;
    buffer.resize(stride * canvas as usize, 0);
    buffer.fill(0);
    for (row, src) in resized
        .as_raw()
        .chunks_exact(resized.width() as usize * 4)
        .enumerate()
    {
        let start = (y + row) * stride + x;
        buffer[start..start + src.len()].copy_from_slice(src);
    }
    Frame {
        pixels: buffer,
        canvas,
        pts,
        duration,
    }
}

fn has_transparency(pixels: &RgbaImage) -> bool {
    pixels.pixels().filter(|pixel| pixel.0[3] == 0).count() * 100
        >= pixels.width() as usize * pixels.height() as usize
}

fn remove_background(image: &mut RgbaImage) {
    // Transparent corners carry no reliable backdrop colour. Sample only visible
    // corners, then let the edge fill pass through transparent padding.
    let (width, height) = image.dimensions();
    let corners = [
        (0, 0),
        (width - 1, 0),
        (0, height - 1),
        (width - 1, height - 1),
    ];
    let mut channels = [0; 3];
    let mut samples = 0;
    for (x, y) in corners {
        let [r, g, b, a] = image.get_pixel(x, y).0;
        if a != 0 {
            for (sum, channel) in channels.iter_mut().zip([r, g, b]) {
                *sum += i32::from(channel);
            }
            samples += 1;
        }
    }
    if samples == 0 {
        return;
    }
    let background = channels.map(|sum| sum / samples);
    let mut visited = vec![false; (width * height) as usize];
    let mut queue = VecDeque::new();
    let mut push = |x, y, image: &mut RgbaImage, queue: &mut VecDeque<(u32, u32)>| {
        let index = (y * width + x) as usize;
        if visited[index] {
            return;
        }
        let pixel = image.get_pixel_mut(x, y);
        let transparent = pixel.0[3] == 0;
        let delta = pixel.0[..3]
            .iter()
            .zip(background)
            .map(|(&a, b)| (i32::from(a) - b).pow(2))
            .sum::<i32>();
        if transparent || delta < 42 * 42 {
            visited[index] = true;
            queue.push_back((x, y));
        }
    };
    for x in 0..width {
        push(x, 0, image, &mut queue);
        push(x, height - 1, image, &mut queue);
    }
    for y in 1..height - 1 {
        push(0, y, image, &mut queue);
        push(width - 1, y, image, &mut queue);
    }
    while let Some((x, y)) = queue.pop_front() {
        image.get_pixel_mut(x, y).0[3] = 0;
        if x > 0 {
            push(x - 1, y, image, &mut queue);
        }
        if x + 1 < width {
            push(x + 1, y, image, &mut queue);
        }
        if y > 0 {
            push(x, y - 1, image, &mut queue);
        }
        if y + 1 < height {
            push(x, y + 1, image, &mut queue);
        }
    }
}

pub fn background(path: &Path) -> Result<RgbaImage> {
    Ok(reader(path)?.decode()?.thumbnail(1024, 1024).into_rgba8())
}

#[cfg(test)]
mod tests {
    use image::Rgba;

    use super::remove_background;

    #[test]
    fn inset_key_background_is_removed_even_with_transparent_corners() {
        let green = Rgba([0, 255, 0, 255]);
        let red = Rgba([240, 0, 0, 255]);
        let transparent = Rgba([0, 0, 0, 0]);
        let mut image = image::RgbaImage::from_pixel(6, 6, green);
        for (x, y) in [(0, 0), (5, 0), (0, 5)] {
            image.put_pixel(x, y, transparent);
        }
        image.put_pixel(3, 3, red);

        remove_background(&mut image);

        assert_eq!(*image.get_pixel(3, 3), red);
        assert_eq!(image.pixels().filter(|pixel| pixel.0[3] != 0).count(), 1);
    }

    #[test]
    fn invisible_corner_rgb_does_not_erase_opaque_black_foreground() {
        let black = Rgba([0, 0, 0, 255]);
        let mut image = image::RgbaImage::new(6, 6);
        image.put_pixel(3, 3, black);

        remove_background(&mut image);

        assert_eq!(*image.get_pixel(3, 3), black);
    }
}

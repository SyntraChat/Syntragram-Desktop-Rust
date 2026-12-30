use image::{
    DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, Pixel, RgbImage, Rgba,
    codecs::jpeg::JpegEncoder,
};
use std::{
    fs::File,
    io::{Cursor, Read, Seek, SeekFrom},
    path::Path,
};

use syntragram_core::live::{IMAGE_INPUT_LIMIT, IMAGE_MAX_SIDE, image_dimensions_allowed};
const DISPLAY_SIDE: u32 = 1600;
pub const UPLOAD_LIMIT: u64 = 10_000_000;

pub struct Upload {
    pub jpeg: Vec<u8>,
    pub preview: Pixels,
    pub width: u32,
    pub height: u32,
}

pub fn image_name(path: &Path) -> bool {
    path.extension()
        .and_then(|part| part.to_str())
        .is_some_and(|extension| {
            ["png", "jpg", "jpeg"]
                .iter()
                .any(|format| extension.eq_ignore_ascii_case(format))
        })
}

#[derive(Debug)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Read,
    Size,
    Unsupported,
    Decode,
}

impl Error {
    pub fn upload_label(self) -> &'static str {
        match self {
            Self::Read => "The selected photo could not be read.",
            Self::Size => "The photo exceeds the upload size or dimension limits.",
            Self::Unsupported => "Choose a PNG or JPEG photo.",
            Self::Decode => "The selected photo is damaged or could not be prepared.",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Read => "The saved image could not be read.",
            Self::Size => "The image exceeds the preview size limit.",
            Self::Unsupported => "Preview supports PNG and JPEG images.",
            Self::Decode => "The saved image is damaged or could not be decoded.",
        }
    }
}

pub fn decode(file: File) -> Result<Pixels, Error> {
    decode_bytes(&read_bytes(file, IMAGE_INPUT_LIMIT)?)
}

fn read_bytes(mut file: File, limit: u64) -> Result<Vec<u8>, Error> {
    let len = file.metadata().map_err(|_| Error::Read)?.len();
    if len > limit {
        return Err(Error::Size);
    }
    file.seek(SeekFrom::Start(0)).map_err(|_| Error::Read)?;
    let mut input = Vec::with_capacity(len as usize);
    file.take(limit + 1)
        .read_to_end(&mut input)
        .map_err(|_| Error::Read)?;
    if input.len() as u64 > limit {
        return Err(Error::Size);
    }
    Ok(input)
}

pub fn prepare_upload(file: File) -> Result<Upload, Error> {
    let image = decode_image(&read_bytes(file, UPLOAD_LIMIT)?, true)?;
    let width = image.width();
    let height = image.height();
    if width.max(height) > width.min(height) * 20 {
        return Err(Error::Size);
    }
    let rgb = if image.color().has_alpha() {
        let rgba = image.into_rgba8();
        RgbImage::from_fn(width, height, |x, y| {
            let mut background = Rgba([255; 4]);
            background.blend(rgba.get_pixel(x, y));
            background.to_rgb()
        })
    } else {
        image.into_rgb8()
    };
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 90)
        .encode_image(&rgb)
        .map_err(decode_error)?;
    if jpeg.len() as u64 > UPLOAD_LIMIT {
        return Err(Error::Size);
    }
    drop(rgb);
    Ok(Upload {
        preview: decode_bytes(&jpeg)?,
        width,
        height,
        jpeg,
    })
}

fn decode_image(input: &[u8], orient: bool) -> Result<DynamicImage, Error> {
    let format = image::guess_format(input).map_err(|_| Error::Unsupported)?;
    if !matches!(format, ImageFormat::Png | ImageFormat::Jpeg) {
        return Err(Error::Unsupported);
    }
    let mut reader = ImageReader::with_format(Cursor::new(input), format);
    let mut limits = Limits::default();
    limits.max_image_width = Some(IMAGE_MAX_SIDE);
    limits.max_image_height = Some(IMAGE_MAX_SIDE);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(decode_error)?;
    let (width, height) = decoder.dimensions();
    if !image_dimensions_allowed(width, height) {
        return Err(Error::Size);
    }
    let orientation = orient.then(|| decoder.orientation().ok()).flatten();
    let mut image = DynamicImage::from_decoder(decoder).map_err(decode_error)?;
    if let Some(orientation) = orientation {
        image.apply_orientation(orientation);
    }
    Ok(image)
}

fn decode_bytes(input: &[u8]) -> Result<Pixels, Error> {
    let image = decode_image(input, false)?;
    let rgba = if image.width() > DISPLAY_SIDE || image.height() > DISPLAY_SIDE {
        image.thumbnail(DISPLAY_SIDE, DISPLAY_SIDE).into_rgba8()
    } else {
        image.into_rgba8()
    };
    Ok(Pixels {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
    })
}

fn decode_error(error: image::ImageError) -> Error {
    match error {
        image::ImageError::Limits(_) => Error::Size,
        _ => Error::Decode,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(width, height)
            .write_to(&mut buf, ImageFormat::Png)
            .unwrap();
        buf.into_inner()
    }

    #[test]
    fn decodes_png_and_jpeg_and_caps_display_dimensions() {
        let mut jpeg = Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(5, 3)
            .write_to(&mut jpeg, ImageFormat::Jpeg)
            .unwrap();
        let jpeg = decode_bytes(jpeg.get_ref()).unwrap();
        assert_eq!((jpeg.width, jpeg.height, jpeg.rgba.len()), (5, 3, 60));
        let preview = decode_bytes(&png(1700, 12)).unwrap();
        assert_eq!(preview.width, DISPLAY_SIDE);
        assert_eq!(
            preview.rgba.len(),
            (preview.width * preview.height * 4) as usize
        );
    }

    #[test]
    fn outgoing_photo_is_normalized_and_ratio_checked() {
        use std::io::Write;
        fn input(width: u32, height: u32) -> File {
            let mut file = tempfile::tempfile().unwrap();
            file.write_all(&png(width, height)).unwrap();
            file
        }
        let photo = prepare_upload(input(9, 6)).unwrap();
        assert_eq!((photo.width, photo.height), (9, 6));
        assert_eq!(image::guess_format(&photo.jpeg).unwrap(), ImageFormat::Jpeg);
        assert!(photo.preview.rgba.iter().all(|byte| *byte == 255));
        assert!(matches!(prepare_upload(input(21, 1)), Err(Error::Size)));
        let file = tempfile::tempfile().unwrap();
        file.set_len(UPLOAD_LIMIT + 1).unwrap();
        assert!(matches!(prepare_upload(file), Err(Error::Size)));
    }

    #[test]
    fn rejects_bad_formats_oversized_dimensions_and_large_input() {
        assert_eq!(decode_bytes(b"plain text").unwrap_err(), Error::Unsupported);
        assert_eq!(
            decode_bytes(b"\x89PNG\r\n\x1a\n").unwrap_err(),
            Error::Decode
        );
        assert_eq!(
            decode_bytes(&png(IMAGE_MAX_SIDE + 1, 1)).unwrap_err(),
            Error::Size
        );
        let file = tempfile::tempfile().unwrap();
        file.set_len(IMAGE_INPUT_LIMIT + 1).unwrap();
        assert_eq!(decode(file).unwrap_err(), Error::Size);
    }
}

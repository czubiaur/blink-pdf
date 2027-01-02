use pdfium_render::prelude::*;
use std::{
    path::Path,
    time::{Duration, Instant},
};

const LIBRARY: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/native/pdfium/lib/libpdfium.dylib"
);

pub fn initialize() -> Result<Pdfium, String> {
    Pdfium::bind_to_library(LIBRARY)
        .map(Pdfium::new)
        .map_err(|e| format!("Cannot load {LIBRARY} ({e}). Run sh scripts/setup-pdfium.sh"))
}

pub fn open<'a>(pdfium: &'a Pdfium, path: &Path) -> Result<PdfDocument<'a>, String> {
    let document = pdfium
        .load_pdf_from_file(path, None)
        .map_err(|e| format!("Cannot open PDF {} ({e})", path.display()))?;
    if document.pages().is_empty() {
        return Err("PDF has no pages".into());
    }
    Ok(document)
}

pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    pub render: Duration,
    pub convert: Duration,
}

fn scaled_height(width: i32, page_width: f32, page_height: f32) -> Result<i32, String> {
    let height = (width as f64 * page_height as f64 / page_width as f64).round();
    // At most 100 MiB per four-channel bitmap, independent of aspect ratio.
    if !(1..=16384).contains(&width)
        || !(1.0..=16384.0).contains(&height)
        || width * height as i32 > 1600 * 16384
    {
        return Err(format!("Unsupported bitmap dimensions {width} x {height}"));
    }
    Ok(height as i32)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

pub fn page(document: &PdfDocument<'_>, index: i32, width: i32) -> Result<Frame, String> {
    page_region(document, index, width, None)
}

pub fn page_region(
    document: &PdfDocument<'_>,
    index: i32,
    width: i32,
    region: Option<Region>,
) -> Result<Frame, String> {
    let start = Instant::now();
    if !(0..document.pages().len()).contains(&index) {
        return Err(format!("Invalid page index {index}"));
    }
    let page = document
        .pages()
        .get(index)
        .map_err(|e| format!("Cannot load page {index} ({e})"))?;
    let bitmap = if let Some(mut r) = region {
        // Only the destination is allocated. The full size defines PDFium's transform.
        let height =
            (width as f64 * page.height().value as f64 / page.width().value as f64).round() as i32;
        // Layout uses a rounded aspect ratio. At the bottom edge it can
        // differ from the original page dimensions by one physical row.
        if (1..=65536).contains(&height) && r.y >= 0 && r.y < height && r.height == height - r.y + 1
        {
            r.height -= 1;
        }
        if !(1..=65536).contains(&width)
            || !(1..=65536).contains(&height)
            || !(1..=8192).contains(&r.width)
            || !(1..=8192).contains(&r.height)
            || r.width * r.height > 8_000_000
            || !(0..=width - r.width).contains(&r.x)
            || !(0..=height - r.height).contains(&r.y)
        {
            return Err("Invalid PDF render region".into());
        }
        let mut bitmap = PdfBitmap::empty(r.width, r.height, PdfBitmapFormat::default())
            .map_err(|e| format!("Cannot allocate page bitmap ({e})"))?;
        let config = PdfRenderConfig::new()
            .set_fixed_size(width, height)
            .set_origin(-r.x, -r.y);
        page.render_into_bitmap_with_config(&mut bitmap, &config)
            .map_err(|e| format!("Cannot render page {index} ({e})"))?;
        bitmap
    } else {
        let height = scaled_height(width, page.width().value, page.height().value)?;
        page.render(width, height, None)
            .map_err(|e| format!("Cannot render page {index} ({e})"))?
    };
    let width = bitmap.width();
    let height = bitmap.height();
    let render = start.elapsed();
    let start = Instant::now();
    let pixels = bitmap.as_rgba_bytes();
    let convert = start.elapsed();
    Ok(Frame {
        width: width as u32,
        height: height as u32,
        pixels,
        render,
        convert,
    })
}

pub fn encode_png(frame: &Frame) -> Result<Vec<u8>, png::EncodingError> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, frame.width, frame.height);
    encoder.set_color(png::ColorType::Rgba);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&frame.pixels)?;
    writer.finish()?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn allocation_limits() {
        assert_eq!(scaled_height(1600, 1600., 16384.), Ok(16384));
        for width in [0, -1, 6000, i32::MAX] {
            assert!(scaled_height(width, 1., 1.).is_err());
        }
        assert!(scaled_height(1, 1., 16385.).is_err());
        assert!(scaled_height(800, 0., 1.).is_err());
    }

    // Bind PDFium once and exercise the full document lifetime on one thread.
    #[test]
    fn multiple_pages_and_png_round_trip() {
        let pdfium = initialize().unwrap();
        let doc = open(&pdfium, Path::new("tests/fixtures/rect.pdf")).unwrap();
        assert_eq!(doc.pages().len(), 2);
        for index in [-1, 2] {
            assert!(page(&doc, index, 800).is_err());
        }
        let blank = page(&doc, 1, 800).unwrap();
        assert_eq!((blank.width, blank.height), (800, 1200));
        assert!(blank.pixels.iter().all(|&b| b == 255));
        let frame = page(&doc, 0, 1600).unwrap();
        let crop = Region {
            x: 375,
            y: 380,
            width: 120,
            height: 100,
        };
        let strip = page_region(&doc, 0, 1600, Some(crop)).unwrap();
        for (row, pixels) in strip
            .pixels
            .chunks_exact(strip.width as usize * 4)
            .enumerate()
        {
            let start = ((380 + row) * 1600 + 375) * 4;
            assert_eq!(pixels, &frame.pixels[start..start + pixels.len()]);
        }
        assert!(page_region(&doc, 0, 1600, Some(Region { x: 1600, ..crop })).is_err());
        drop(doc);
        assert_eq!((frame.width, frame.height), (1600, 2400));
        let center = (1200 * 1600 + 800) * 4;
        assert_eq!(&frame.pixels[center..center + 4], &[255, 0, 0, 255]);
        let png = encode_png(&frame).unwrap();
        let mut reader = png::Decoder::new(Cursor::new(png)).read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut pixels).unwrap();
        assert_eq!((info.width, info.height), (1600, 2400));
        assert_eq!(info.color_type, png::ColorType::Rgba);
        assert_eq!(pixels, frame.pixels);
    }
}

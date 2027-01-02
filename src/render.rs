use pdfium_render::prelude::*;
use std::{
    path::Path,
    time::{Duration, Instant},
};

const LIBRARY: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/native/pdfium/lib/libpdfium.dylib"
);
const WIDTH: i32 = 1600;

pub struct Rendered {
    pub pages: i32,
    pub png: Vec<u8>,
    pub init: Duration,
    pub open: Duration,
    pub render: Duration,
    pub encode: Duration,
}

pub fn first_page(path: &Path) -> Result<Rendered, String> {
    let start = Instant::now();
    let bindings = Pdfium::bind_to_library(LIBRARY)
        .map_err(|e| format!("Cannot load {LIBRARY} ({e}). Run sh scripts/setup-pdfium.sh"))?;
    let pdfium = Pdfium::new(bindings);
    let init = start.elapsed();

    let start = Instant::now();
    let document = pdfium
        .load_pdf_from_file(path, None)
        .map_err(|e| format!("Cannot open PDF {} ({e})", path.display()))?;
    let pages = document.pages().len();
    let open = start.elapsed();
    if pages < 1 {
        return Err("PDF has no pages".into());
    }

    let start = Instant::now();
    let page = document
        .pages()
        .get(0)
        .map_err(|e| format!("Cannot load page 1 ({e})"))?;
    let height = (WIDTH as f64 * page.height().value as f64 / page.width().value as f64).round();
    // Bound the bitmap allocation for malformed or unusually tall pages.
    if !(1.0..=16384.0).contains(&height) {
        return Err(format!(
            "Unsupported page height at {WIDTH}px width ({height}px)"
        ));
    }
    let bitmap = page
        .render(WIDTH, height as i32, None)
        .map_err(|e| format!("Cannot render page 1 ({e})"))?;
    let pixels = bitmap.as_rgba_bytes();
    let render = start.elapsed();

    let start = Instant::now();
    let png = encode_png(&pixels, bitmap.width() as u32, bitmap.height() as u32)
        .map_err(|e| format!("Cannot encode PNG ({e})"))?;
    let encode = start.elapsed();
    Ok(Rendered {
        pages,
        png,
        init,
        open,
        render,
        encode,
    })
}

fn encode_png(pixels: &[u8], width: u32, height: u32) -> Result<Vec<u8>, png::EncodingError> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, width, height);
    encoder.set_color(png::ColorType::Rgba);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(pixels)?;
    writer.finish()?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn renders_first_page_in_rgba() {
        let result = first_page(Path::new("tests/fixtures/rect.pdf")).unwrap();
        assert_eq!(result.pages, 2);
        let mut reader = png::Decoder::new(Cursor::new(result.png))
            .read_info()
            .unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let frame = reader.next_frame(&mut pixels).unwrap();
        assert_eq!((frame.width, frame.height), (1600, 2400));
        assert_eq!(frame.color_type, png::ColorType::Rgba);
        assert_eq!(&pixels[..4], &[255, 255, 255, 255]);
        let center = (1200 * 1600 + 800) * 4;
        assert_eq!(&pixels[center..center + 4], &[255, 0, 0, 255]);
    }
}

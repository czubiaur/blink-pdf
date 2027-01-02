mod bench;
mod render;
mod viewer;

use std::{env, fs::File, io::Write, path::PathBuf, process::ExitCode, time::Instant};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("blink: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let mut args = env::args_os().skip(1);
    let usage = "Usage: blink --view [FILE] | blink FILE [OUTPUT.png] | blink --bench ...";
    let Some(input) = args.next() else {
        return viewer::run(None);
    };
    if input == "--view" {
        let path = args.next().map(PathBuf::from);
        if args.next().is_some() {
            return Err(usage.into());
        }
        return viewer::run(path);
    }
    let input = PathBuf::from(input);
    if input.as_os_str() == "--bench" {
        return bench::run(args.collect());
    }
    let output = PathBuf::from(args.next().unwrap_or_else(|| "page-1.png".into()));
    if args.next().is_some() {
        return Err(usage.into());
    }
    let start = Instant::now();
    let pdfium = render::initialize()?;
    let init = start.elapsed();
    let start = Instant::now();
    let document = render::open(&pdfium, &input)?;
    let open = start.elapsed();
    let frame = render::page(&document, 0, 1600)?;
    let start = Instant::now();
    let png = render::encode_png(&frame).map_err(|e| format!("Cannot encode PNG ({e})"))?;
    let encode = start.elapsed();
    println!("Pages: {}", document.pages().len());
    println!("PDFium initialization: {init:?}");
    println!("Document opening: {open:?}");
    println!("Page rendering: {:?}", frame.render + frame.convert);
    println!("PNG encoding: {encode:?}");
    File::create_new(&output)
        .and_then(|mut file| file.write_all(&png))
        .map_err(|e| format!("Cannot write {} ({e})", output.display()))?;
    println!("Saved {}", output.display());
    Ok(())
}

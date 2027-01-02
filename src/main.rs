mod render;

use std::{env, fs::File, io::Write, path::PathBuf, process::ExitCode};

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
    let usage = "Usage: blink <input.pdf> [output.png]";
    let input = PathBuf::from(args.next().ok_or(usage)?);
    let output = PathBuf::from(args.next().unwrap_or_else(|| "page-1.png".into()));
    if args.next().is_some() {
        return Err(usage.into());
    }
    let result = render::first_page(&input)?;
    println!("Pages: {}", result.pages);
    println!("PDFium initialization: {:?}", result.init);
    println!("Document opening: {:?}", result.open);
    println!("Page rendering: {:?}", result.render);
    println!("PNG encoding: {:?}", result.encode);
    File::create_new(&output)
        .and_then(|mut file| file.write_all(&result.png))
        .map_err(|e| format!("Cannot write {} ({e})", output.display()))?;
    println!("Saved {}", output.display());
    Ok(())
}

use crate::render;
use std::{ffi::OsString, path::Path, time::Instant};

pub fn run(args: Vec<OsString>) -> Result<(), String> {
    let usage = "Usage: blink --bench FILE WIDTH PAGE[,PAGE...] ITERATIONS [--png]";
    let png = args.len() == 5 && args[4] == "--png";
    if args.len() != 4 && !png {
        return Err(usage.into());
    }
    let width = args[1].to_string_lossy().parse().map_err(|_| usage)?;
    let pages = args[2]
        .to_string_lossy()
        .split(',')
        .map(str::parse::<i32>)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| usage)?;
    let count = args[3]
        .to_string_lossy()
        .parse::<u32>()
        .map_err(|_| usage)?;
    if count == 0 {
        return Err(usage.into());
    }

    let process = Instant::now();
    let pdfium = render::initialize()?;
    let init = process.elapsed();
    let start = Instant::now();
    let document = render::open(&pdfium, Path::new(&args[0]))?;
    let open = start.elapsed();

    // A single request starts at initialization. Reused documents get one warm-up pass.
    let fresh = count == 1 && pages.len() == 1;
    for iteration in u32::from(fresh)..=count {
        for &index in &pages {
            let start = if fresh { process } else { Instant::now() };
            let frame = render::page(&document, index, width)?;
            let encoding = Instant::now();
            let bytes = png
                .then(|| render::encode_png(&frame))
                .transpose()
                .map_err(|e| e.to_string())?;
            let encode = encoding.elapsed();
            let total = start.elapsed();
            std::hint::black_box((&frame.pixels, &bytes));
            if iteration > 0 {
                println!(
                    "{iteration},{index},{width},{},{},{},{},{},{},{}",
                    frame.height,
                    init.as_nanos(),
                    open.as_nanos(),
                    frame.render.as_nanos(),
                    frame.convert.as_nanos(),
                    if png { encode.as_nanos() } else { 0 },
                    total.as_nanos()
                );
            }
        }
    }
    Ok(())
}

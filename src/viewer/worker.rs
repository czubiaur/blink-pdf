use crate::render;
use eframe::egui;
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver, SyncSender},
    thread,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Key {
    pub document: u64,
    pub index: usize,
    pub width: i32,
    pub region: Option<render::Region>,
}

pub enum Request {
    Open(u64, PathBuf),
    Page(Key),
}

pub enum Reply {
    Open(u64, Result<Vec<f32>, String>),
    Page(Key, Result<render::Frame, String>),
    Fatal(String),
}

pub fn start(ctx: egui::Context) -> (SyncSender<Request>, Receiver<Reply>) {
    let (send, requests) = mpsc::sync_channel(1);
    let (results, receive) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let reply = |msg| {
            let sent = results.send(msg).is_ok();
            ctx.request_repaint();
            sent
        };
        let pdfium = match render::initialize() {
            Ok(engine) => engine,
            Err(error) => {
                reply(Reply::Fatal(error));
                return;
            }
        };
        // Both locals stay on this thread. The document borrows the engine.
        let mut document = None;
        for request in requests {
            let result = match request {
                Request::Open(id, path) => {
                    document = None;
                    let sizes = render::open(&pdfium, &path).and_then(|doc| {
                        let pages = doc.pages();
                        if pages.len() > 100_000 {
                            return Err("Document exceeds 100,000 pages".into());
                        }
                        let ratios = (0..pages.len())
                            .map(|i| {
                                let size = pages
                                    .page_size(i)
                                    .map_err(|e| format!("Page {}: {e}", i + 1))?;
                                let ratio = size.height().value / size.width().value;
                                if !(0.001..=1000.).contains(&ratio) {
                                    return Err(format!("Invalid size on page {}", i + 1));
                                }
                                Ok(ratio)
                            })
                            .collect::<Result<Vec<_>, String>>()?;
                        document = Some(doc);
                        Ok(ratios)
                    });
                    Reply::Open(id, sizes)
                }
                Request::Page(key) => Reply::Page(
                    key,
                    document
                        .as_ref()
                        .ok_or_else(|| "No document".to_string())
                        .and_then(|doc| {
                            render::page_region(doc, key.index as i32, key.width, key.region)
                        }),
                ),
            };
            if !reply(result) {
                break;
            }
        }
    });
    (send, receive)
}

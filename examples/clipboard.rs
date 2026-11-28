use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::sync::{Arc, Mutex};

fn main() {
    let app = una::App::new("clipboard").unwrap();
    let waker = app.waker();
    let read: Arc<Mutex<Option<String>>> = Arc::default();
    app.run(move |ui| {
        ui.column(|ui| {
            ui.label("The clipboard offers:");
            let types = ui.clipboard_types().to_vec();
            if types.is_empty() {
                ui.label("  nothing");
            }
            for mime in &types {
                if ui.button(&format!("Read {mime}")).clicked
                    && let Some(pipe) = ui.receive_clipboard(mime)
                {
                    let (read, waker, mime) = (read.clone(), waker.clone(), mime.clone());
                    std::thread::spawn(move || {
                        let mut bytes = Vec::new();
                        let _ = std::fs::File::from(pipe).read_to_end(&mut bytes);
                        *read.lock().unwrap() = Some(format!("{} bytes of {mime}", bytes.len()));
                        waker.wake();
                    });
                }
            }
            if let Some(read) = read.lock().unwrap().as_deref() {
                ui.label(&format!("Read {read}"));
            }
            ui.label(&format!(
                "The primary selection offers {} types.",
                ui.primary_types().len()
            ));
            if ui.button("Copy a PNG").clicked {
                let png: Arc<[u8]> = png().into();
                ui.offer_clipboard(vec!["image/png".to_string()], move |_, pipe| {
                    write_on_a_thread(pipe, png.clone());
                });
            }
            if ui.button("Copy text").clicked {
                ui.set_clipboard("text from una's clipboard example");
            }
        });
    });
}

fn write_on_a_thread(pipe: OwnedFd, bytes: Arc<[u8]>) {
    std::thread::spawn(move || {
        let _ = std::fs::File::from(pipe).write_all(&bytes);
    });
}

/// A 16 by 16 PNG of a red and blue gradient.
fn png() -> Vec<u8> {
    let size = 16u32;
    let mut pixels = Vec::new();
    for y in 0..size {
        // the filter type of the row, none
        pixels.push(0);
        for x in 0..size {
            pixels.extend([(x * 16) as u8, 0, (y * 16) as u8, 255]);
        }
    }

    // a zlib stream of one stored deflate block
    let mut zlib = vec![0x78, 0x01, 0x01];
    let len = pixels.len() as u16;
    zlib.extend(len.to_le_bytes());
    zlib.extend((!len).to_le_bytes());
    zlib.extend(&pixels);
    zlib.extend(adler32(&pixels).to_be_bytes());

    let mut header = Vec::new();
    header.extend(size.to_be_bytes());
    header.extend(size.to_be_bytes());
    // 8 bits a channel, RGBA, then the default compression, filter and
    // interlace methods
    header.extend([8, 6, 0, 0, 0]);

    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    for (kind, data) in [(b"IHDR", header), (b"IDAT", zlib), (b"IEND", Vec::new())] {
        png.extend((data.len() as u32).to_be_bytes());
        let start = png.len();
        png.extend(kind);
        png.extend(&data);
        let crc = crc32(&png[start..]);
        png.extend(crc.to_be_bytes());
    }
    png
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= byte as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
        }
    }
    !crc
}

fn adler32(bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in bytes {
        a = (a + byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

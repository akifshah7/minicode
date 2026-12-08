//! Writes the canvas as a PNG file. The compression is zlib's; the PNG
//! wrapping around it is done here.

use std::ffi::{c_int, c_uint, c_ulong};
use std::io;
use std::path::Path;

#[link(name = "z")]
unsafe extern "C" {
    fn compressBound(source_len: c_ulong) -> c_ulong;
    fn compress2(
        dest: *mut u8,
        dest_len: *mut c_ulong,
        source: *const u8,
        source_len: c_ulong,
        level: c_int,
    ) -> c_int;
    fn crc32(crc: c_ulong, buf: *const u8, len: c_uint) -> c_ulong;
    #[cfg(test)]
    fn uncompress(
        dest: *mut u8,
        dest_len: *mut c_ulong,
        source: *const u8,
        source_len: c_ulong,
    ) -> c_int;
}

fn deflate(data: &[u8]) -> Vec<u8> {
    // SAFETY: the output buffer is as large as zlib says the worst case needs,
    // and zlib reports how much of it was filled.
    unsafe {
        let mut len = compressBound(data.len() as c_ulong);
        let mut out = vec![0u8; len as usize];
        let status = compress2(
            out.as_mut_ptr(),
            &mut len,
            data.as_ptr(),
            data.len() as c_ulong,
            6,
        );
        assert_eq!(status, 0, "zlib failed to compress");
        out.truncate(len as usize);
        out
    }
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend((data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend(kind);
    out.extend(data);
    // SAFETY: the pointer and length describe the bytes just written.
    let crc = unsafe { crc32(0, out[start..].as_ptr(), (out.len() - start) as c_uint) };
    out.extend((crc as u32).to_be_bytes());
}

/// Encodes `w`x`h` pixels (`0x__RRGGBB`, top row first) as an RGB PNG.
pub fn encode(w: usize, h: usize, pixels: &[u32]) -> Vec<u8> {
    assert_eq!(pixels.len(), w * h);
    let mut raw = Vec::with_capacity(h * (1 + w * 3));
    for row in pixels.chunks(w.max(1)) {
        raw.push(0); // this row is stored unfiltered
        for &p in row {
            raw.extend([(p >> 16) as u8, (p >> 8) as u8, p as u8]);
        }
    }
    let mut header = Vec::with_capacity(13);
    header.extend((w as u32).to_be_bytes());
    header.extend((h as u32).to_be_bytes());
    header.extend([8, 2, 0, 0, 0]); // 8 bits per channel, RGB, no interlacing

    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &deflate(&raw));
    chunk(&mut out, b"IEND", &[]);
    out
}

pub fn write(path: &Path, w: usize, h: usize, pixels: &[u32]) -> io::Result<()> {
    std::fs::write(path, encode(w, h, pixels))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Splits a PNG into its chunks, checking each checksum.
    fn chunks(png: &[u8]) -> Vec<(String, Vec<u8>)> {
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        let mut out = Vec::new();
        let mut at = 8;
        while at < png.len() {
            let len = u32::from_be_bytes(png[at..at + 4].try_into().unwrap()) as usize;
            let body = &png[at + 4..at + 8 + len];
            let stored = u32::from_be_bytes(png[at + 8 + len..at + 12 + len].try_into().unwrap());
            let crc = unsafe { crc32(0, body.as_ptr(), body.len() as c_uint) } as u32;
            assert_eq!(crc, stored);
            out.push((
                String::from_utf8(body[..4].to_vec()).unwrap(),
                body[4..].to_vec(),
            ));
            at += 12 + len;
        }
        out
    }

    #[test]
    fn png_holds_the_pixels_it_was_given() {
        let (w, h) = (5usize, 3usize);
        let pixels: Vec<u32> = (0..15u32).map(|i| 0xFF00_0000 | (i * 0x11_0703)).collect();
        let parts = chunks(&encode(w, h, &pixels));
        let kinds: Vec<&str> = parts.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(kinds, ["IHDR", "IDAT", "IEND"]);
        assert_eq!(parts[0].1, [0, 0, 0, 5, 0, 0, 0, 3, 8, 2, 0, 0, 0]);

        let mut raw = vec![0u8; h * (1 + w * 3)];
        let mut len = raw.len() as c_ulong;
        let status = unsafe {
            uncompress(
                raw.as_mut_ptr(),
                &mut len,
                parts[1].1.as_ptr(),
                parts[1].1.len() as c_ulong,
            )
        };
        assert_eq!((status, len as usize), (0, raw.len()));
        for (y, row) in raw.chunks(1 + w * 3).enumerate() {
            assert_eq!(row[0], 0);
            for x in 0..w {
                let p = pixels[y * w + x];
                assert_eq!(
                    row[1 + x * 3..4 + x * 3],
                    [(p >> 16) as u8, (p >> 8) as u8, p as u8]
                );
            }
        }
    }
}

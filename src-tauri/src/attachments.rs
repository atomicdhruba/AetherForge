//! Native local file and Windows clipboard attachment helpers (zero extra dependencies).

use std::path::Path;

use serde::{Deserialize, Serialize};

const MAX_ATTACHMENT_FILES: usize = 12;
const MAX_IMAGE_BYTES: u64 = 15 * 1024 * 1024;
const MAX_TEXT_BYTES: usize = 512 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LocalAttachmentPayload {
    pub name: String,
    pub kind: String, // "image" | "document"
    pub media_type: String,
    pub data: String,
    pub size_bytes: u64,
    pub local_path: Option<String>,
}

/// Standard RFC 4648 base64 encoder (keeps `src-tauri/Cargo.toml` free of extra direct deps).
fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn image_media_type(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        "bmp" => Some("image/bmp"),
        "svg" => Some("image/svg+xml"),
        "ico" => Some("image/x-icon"),
        _ => None,
    }
}

/// Reads up to 12 regular local files into `LocalAttachmentPayload` entries.
/// Skips directories and missing paths gracefully.
pub fn read_local_attachment_paths_impl(
    paths: &[String],
) -> Result<Vec<LocalAttachmentPayload>, String> {
    let mut out = Vec::new();
    for raw in paths {
        if out.len() >= MAX_ATTACHMENT_FILES {
            break;
        }
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let path = Path::new(trimmed);
        let Ok(meta) = std::fs::metadata(path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let size_bytes = meta.len();
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("attachment")
            .to_string();
        let local_path = Some(trimmed.to_string());

        if let Some(media_type) = image_media_type(path) {
            if size_bytes > MAX_IMAGE_BYTES {
                return Err(format!(
                    "Image '{name}' exceeds the 15 MiB limit ({size_bytes} bytes)"
                ));
            }
            let bytes = std::fs::read(path)
                .map_err(|e| format!("Failed reading image '{name}': {e}"))?;
            out.push(LocalAttachmentPayload {
                name,
                kind: "image".to_string(),
                media_type: media_type.to_string(),
                data: encode_base64(&bytes),
                size_bytes,
                local_path,
            });
            continue;
        }

        // Read up to MAX_TEXT_BYTES + 1 to detect truncation without loading huge binaries.
        let bytes = read_prefix_bytes(path, MAX_TEXT_BYTES + 1)
            .map_err(|e| format!("Failed reading file '{name}': {e}"))?;
        let truncated = bytes.len() > MAX_TEXT_BYTES;
        let slice = if truncated {
            &bytes[..MAX_TEXT_BYTES]
        } else {
            &bytes[..]
        };

        let is_binary = slice.contains(&0);
        let text_attempt = if is_binary {
            None
        } else {
            std::str::from_utf8(slice).ok()
        };

        let data = match text_attempt {
            Some(text) => {
                let mut body = format!("[File: {}]\n{text}", path.display());
                if truncated {
                    body.push_str("\n...[truncated at 512 KiB]");
                }
                body
            }
            None => format!(
                "[Binary file attached: {name} ({size_bytes} bytes) — path: {}]",
                path.display()
            ),
        };

        out.push(LocalAttachmentPayload {
            name,
            kind: "document".to_string(),
            media_type: "text/plain".to_string(),
            data,
            size_bytes,
            local_path,
        });
    }
    Ok(out)
}

fn read_prefix_bytes(path: &Path, limit: usize) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let file = std::fs::File::open(path)?;
    let mut buf = Vec::with_capacity(limit.min(64 * 1024));
    file.take(limit as u64).read_to_end(&mut buf)?;
    Ok(buf)
}

/// Wraps raw Windows `CF_DIB` bytes into a complete `.bmp` file buffer with a 14-byte `BITMAPFILEHEADER`.
pub fn wrap_dib_as_bmp(dib: &[u8]) -> Result<Vec<u8>, String> {
    if dib.len() < 40 {
        return Err("Invalid CF_DIB payload (shorter than 40-byte BITMAPINFOHEADER)".to_string());
    }
    let bi_size = u32::from_le_bytes([dib[0], dib[1], dib[2], dib[3]]);
    if bi_size < 40 || (bi_size as usize) > dib.len() {
        return Err(format!("Invalid DIB header size: {bi_size}"));
    }
    let bi_bit_count = u16::from_le_bytes([dib[14], dib[15]]);
    let bi_compression = u32::from_le_bytes([dib[16], dib[17], dib[18], dib[19]]);
    let bi_clr_used = u32::from_le_bytes([dib[32], dib[33], dib[34], dib[35]]);

    const BI_BITFIELDS: u32 = 3;
    let mask_bytes: u32 = if bi_compression == BI_BITFIELDS && bi_size == 40 {
        12
    } else {
        0
    };
    let color_entries: u32 = if bi_clr_used > 0 {
        bi_clr_used
    } else if bi_bit_count <= 8 {
        1u32 << (bi_bit_count as u32)
    } else {
        0
    };
    let palette_bytes = color_entries.saturating_mul(4);
    let bf_size = 14u32
        .checked_add(dib.len() as u32)
        .ok_or_else(|| "DIB payload exceeds 32-bit BMP size limit".to_string())?;
    let bf_off_bits = 14u32
        .saturating_add(bi_size)
        .saturating_add(mask_bytes)
        .saturating_add(palette_bytes)
        .min(bf_size);

    let mut bmp = Vec::with_capacity(14 + dib.len());
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&bf_size.to_le_bytes());
    bmp.extend_from_slice(&0u16.to_le_bytes()); // bfReserved1
    bmp.extend_from_slice(&0u16.to_le_bytes()); // bfReserved2
    bmp.extend_from_slice(&bf_off_bits.to_le_bytes());
    bmp.extend_from_slice(dib);
    Ok(bmp)
}

#[cfg(windows)]
pub fn read_clipboard_attachments_impl() -> Result<Vec<LocalAttachmentPayload>, String> {
    use std::ffi::c_void;
    use std::ptr;

    const CF_DIB: u32 = 8;
    const CF_HDROP: u32 = 15;

    #[link(name = "user32")]
    extern "system" {
        fn OpenClipboard(hwnd_new_owner: *mut c_void) -> i32;
        fn CloseClipboard() -> i32;
        fn GetClipboardData(u_format: u32) -> *mut c_void;
        fn RegisterClipboardFormatW(lpsz_format: *const u16) -> u32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalLock(h_mem: *mut c_void) -> *mut c_void;
        fn GlobalUnlock(h_mem: *mut c_void) -> i32;
        fn GlobalSize(h_mem: *mut c_void) -> usize;
    }
    #[link(name = "shell32")]
    extern "system" {
        fn DragQueryFileW(
            h_drop: *mut c_void,
            i_file: u32,
            lpsz_file: *mut u16,
            cch: u32,
        ) -> u32;
    }

    struct ClipboardGuard;
    impl Drop for ClipboardGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseClipboard();
            }
        }
    }

    // Retry briefly in case another app momentarily holds the clipboard lock.
    let mut opened = false;
    for _ in 0..4 {
        if unsafe { OpenClipboard(ptr::null_mut()) } != 0 {
            opened = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    if !opened {
        return Ok(Vec::new());
    }
    let _guard = ClipboardGuard;

    // Helper to copy raw bytes out of an HGLOBAL clipboard handle.
    let read_hglobal_bytes = |handle: *mut c_void| -> Option<Vec<u8>> {
        if handle.is_null() {
            return None;
        }
        unsafe {
            let size = GlobalSize(handle);
            if size == 0 || (size as u64) > MAX_IMAGE_BYTES {
                return None;
            }
            let ptr = GlobalLock(handle) as *const u8;
            if ptr.is_null() {
                return None;
            }
            let slice = std::slice::from_raw_parts(ptr, size);
            let copied = slice.to_vec();
            let _ = GlobalUnlock(handle);
            Some(copied)
        }
    };

    // 1. Explorer-copied files via CF_HDROP
    let hdrop = unsafe { GetClipboardData(CF_HDROP) };
    if !hdrop.is_null() {
        let count = unsafe { DragQueryFileW(hdrop, u32::MAX, ptr::null_mut(), 0) };
        let mut paths = Vec::new();
        for i in 0..count.min(MAX_ATTACHMENT_FILES as u32) {
            let len = unsafe { DragQueryFileW(hdrop, i, ptr::null_mut(), 0) };
            if len == 0 {
                continue;
            }
            let mut buf = vec![0u16; (len as usize) + 1];
            let written = unsafe { DragQueryFileW(hdrop, i, buf.as_mut_ptr(), buf.len() as u32) };
            if written > 0 {
                paths.push(String::from_utf16_lossy(&buf[..written as usize]));
            }
        }
        if !paths.is_empty() {
            drop(_guard);
            return read_local_attachment_paths_impl(&paths);
        }
    }

    // 2. Registered "PNG" clipboard format
    let png_name: Vec<u16> = "PNG\0".encode_utf16().collect();
    let cf_png = unsafe { RegisterClipboardFormatW(png_name.as_ptr()) };
    if cf_png != 0 {
        let hpng = unsafe { GetClipboardData(cf_png) };
        if let Some(bytes) = read_hglobal_bytes(hpng) {
            let size_bytes = bytes.len() as u64;
            return Ok(vec![LocalAttachmentPayload {
                name: "pasted-image.png".to_string(),
                kind: "image".to_string(),
                media_type: "image/png".to_string(),
                data: encode_base64(&bytes),
                size_bytes,
                local_path: None,
            }]);
        }
    }

    // 3. Fallback CF_DIB wrapped as BMP (frontend normalizes BMP -> PNG via canvas)
    let hdib = unsafe { GetClipboardData(CF_DIB) };
    if let Some(dib_bytes) = read_hglobal_bytes(hdib) {
        if let Ok(bmp_bytes) = wrap_dib_as_bmp(&dib_bytes) {
            let size_bytes = bmp_bytes.len() as u64;
            return Ok(vec![LocalAttachmentPayload {
                name: "pasted-image.bmp".to_string(),
                kind: "image".to_string(),
                media_type: "image/bmp".to_string(),
                data: encode_base64(&bmp_bytes),
                size_bytes,
                local_path: None,
            }]);
        }
    }

    Ok(Vec::new())
}

#[cfg(not(windows))]
pub fn read_clipboard_attachments_impl() -> Result<Vec<LocalAttachmentPayload>, String> {
    Ok(Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_base64_matches_rfc4648_vectors() {
        assert_eq!(encode_base64(b""), "");
        assert_eq!(encode_base64(b"f"), "Zg==");
        assert_eq!(encode_base64(b"fo"), "Zm8=");
        assert_eq!(encode_base64(b"foo"), "Zm9v");
        assert_eq!(encode_base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn read_local_attachment_paths_handles_image_text_binary_and_missing() {
        let dir = std::env::temp_dir().join(format!("af_attach_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        let img_path = dir.join("pixel.png");
        let img_bytes = b"\x89PNG\r\n\x1a\nfake";
        std::fs::write(&img_path, img_bytes).unwrap();

        let txt_path = dir.join("notes.txt");
        std::fs::write(&txt_path, "hello world").unwrap();

        let bin_path = dir.join("archive.bin");
        std::fs::write(&bin_path, b"\x00\x01\x02\xff").unwrap();

        let missing_path = dir.join("does-not-exist.txt");

        let payloads = read_local_attachment_paths_impl(&[
            img_path.to_string_lossy().to_string(),
            txt_path.to_string_lossy().to_string(),
            bin_path.to_string_lossy().to_string(),
            dir.to_string_lossy().to_string(),
            missing_path.to_string_lossy().to_string(),
        ])
        .unwrap();

        assert_eq!(payloads.len(), 3);
        assert_eq!(payloads[0].kind, "image");
        assert_eq!(payloads[0].media_type, "image/png");
        assert_eq!(payloads[0].data, encode_base64(img_bytes));

        assert_eq!(payloads[1].kind, "document");
        assert!(payloads[1].data.contains("[File:"));
        assert!(payloads[1].data.contains("hello world"));

        assert_eq!(payloads[2].kind, "document");
        assert!(payloads[2].data.contains("[Binary file attached: archive.bin"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wrap_dib_as_bmp_computes_header_and_offset() {
        // 40-byte BITMAPINFOHEADER (24-bit BI_RGB) + 4 pixel bytes
        let mut dib = vec![0u8; 44];
        dib[0..4].copy_from_slice(&40u32.to_le_bytes()); // biSize
        dib[14..16].copy_from_slice(&24u16.to_le_bytes()); // biBitCount
        dib[16..20].copy_from_slice(&0u32.to_le_bytes()); // BI_RGB
        let bmp = wrap_dib_as_bmp(&dib).unwrap();
        assert_eq!(&bmp[0..2], b"BM");
        assert_eq!(u32::from_le_bytes(bmp[2..6].try_into().unwrap()), 58);
        assert_eq!(u32::from_le_bytes(bmp[10..14].try_into().unwrap()), 54);
        assert_eq!(bmp.len(), 58);

        // 40-byte BITMAPINFOHEADER with BI_BITFIELDS (3) adds 12 mask bytes
        dib[16..20].copy_from_slice(&3u32.to_le_bytes());
        let mut dib_bf = dib.clone();
        dib_bf.extend_from_slice(&[0u8; 12]);
        let bmp_bf = wrap_dib_as_bmp(&dib_bf).unwrap();
        assert_eq!(u32::from_le_bytes(bmp_bf[10..14].try_into().unwrap()), 66);

        // 8-bit indexed palette adds 256 * 4 = 1024 bytes when biClrUsed == 0
        let mut dib_pal = vec![0u8; 40 + 1024 + 4];
        dib_pal[0..4].copy_from_slice(&40u32.to_le_bytes());
        dib_pal[14..16].copy_from_slice(&8u16.to_le_bytes());
        let bmp_pal = wrap_dib_as_bmp(&dib_pal).unwrap();
        assert_eq!(
            u32::from_le_bytes(bmp_pal[10..14].try_into().unwrap()),
            14 + 40 + 1024
        );

        assert!(wrap_dib_as_bmp(&[0u8; 10]).is_err());
    }
}

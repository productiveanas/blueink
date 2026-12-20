use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

const MAX_HEADER_BYTES: usize = 64 * 1024;
const STREAM_CHUNK_BYTES: usize = 64 * 1024;

pub struct HttpHead {
    pub method: String,
    pub full_path: String,
    pub headers: HashMap<String, String>,
    pub initial_body: Vec<u8>,
    pub content_length: u64,
}

impl HttpHead {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(&name.to_ascii_lowercase()).map(|s| s.as_str())
    }
}

/// Reads only the HTTP/1.1 request head (up to 64 KiB) without buffering the body in RAM.
pub fn read_http_head<R: Read>(stream: &mut R) -> Option<HttpHead> {
    let mut raw = Vec::with_capacity(2048);
    let mut buf = [0u8; 4096];

    let header_end = loop {
        if raw.len() > MAX_HEADER_BYTES {
            return None;
        }
        let n = stream.read(&mut buf).ok()?;
        if n == 0 {
            return None;
        }
        raw.extend_from_slice(&buf[..n]);
        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };

    let hdr_str = String::from_utf8_lossy(&raw[..header_end - 4]);
    let mut lines = hdr_str.lines();
    let request_line = lines.next()?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_string();
    let full_path = parts.next()?.to_string();

    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    let content_length = headers
        .get("content-length")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);

    let initial_body = raw[header_end..].to_vec();
    Some(HttpHead {
        method,
        full_path,
        headers,
        initial_body,
        content_length,
    })
}

/// Streams a request body directly from the socket to disk in 64 KiB chunks while computing
/// BLAKE3 on the fly. Uses constant memory regardless of upload size, then atomically renames.
pub fn stream_body_to_file<R: Read>(
    stream: &mut R,
    initial_body: &[u8],
    content_length: u64,
    dest_path: &Path,
    max_bytes: u64,
) -> Result<(u64, String), String> {
    if content_length > max_bytes {
        return Err(format!(
            "Upload exceeds limit of {} MiB",
            max_bytes / (1024 * 1024)
        ));
    }

    if let Some(parent) = dest_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create dir failed: {}", e))?;
    }

    let tmp_path = dest_path.with_extension("blueink.tmp");
    let mut file = File::create(&tmp_path).map_err(|e| format!("create temp file failed: {}", e))?;
    let mut hasher = blake3::Hasher::new();
    let mut written: u64 = 0;

    let first_take = (initial_body.len() as u64).min(content_length) as usize;
    if first_take > 0 {
        let slice = &initial_body[..first_take];
        if let Err(e) = file.write_all(slice) {
            let _ = fs::remove_file(&tmp_path);
            return Err(format!("write failed: {}", e));
        }
        hasher.update(slice);
        written += first_take as u64;
    }

    let mut buf = vec![0u8; STREAM_CHUNK_BYTES];
    while written < content_length {
        let want = (content_length - written).min(buf.len() as u64) as usize;
        let n = match stream.read(&mut buf[..want]) {
            Ok(0) => {
                let _ = fs::remove_file(&tmp_path);
                return Err("Client closed connection before upload completed".into());
            }
            Ok(n) => n,
            Err(e) => {
                let _ = fs::remove_file(&tmp_path);
                return Err(format!("read failed: {}", e));
            }
        };
        if let Err(e) = file.write_all(&buf[..n]) {
            let _ = fs::remove_file(&tmp_path);
            return Err(format!("write failed: {}", e));
        }
        hasher.update(&buf[..n]);
        written += n as u64;
    }

    if let Err(e) = file.sync_data() {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("fsync failed: {}", e));
    }
    drop(file);

    if let Err(e) = fs::rename(&tmp_path, dest_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("atomic rename failed: {}", e));
    }

    Ok((written, hasher.finalize().to_hex().to_string()))
}

/// Parses HTTP `Range: bytes=start-end` into inclusive `(start, end)` bounds.
/// Returns `None` if absent/unsupported, `Some(Err(()))` if unsatisfiable (`416`).
pub fn parse_range_header(range_hdr: Option<&str>, total_len: u64) -> Option<Result<(u64, u64), ()>> {
    let raw = range_hdr?.trim();
    let spec = raw.strip_prefix("bytes=")?;
    if spec.contains(',') {
        return None;
    }
    if total_len == 0 {
        return Some(Err(()));
    }
    let (start_s, end_s) = spec.split_once('-')?;
    let start_s = start_s.trim();
    let end_s = end_s.trim();

    if start_s.is_empty() {
        // Suffix range: bytes=-500
        let suffix: u64 = end_s.parse().ok()?;
        if suffix == 0 {
            return Some(Err(()));
        }
        let start = total_len.saturating_sub(suffix);
        return Some(Ok((start, total_len - 1)));
    }

    let start: u64 = start_s.parse().ok()?;
    if start >= total_len {
        return Some(Err(()));
    }
    let end = if end_s.is_empty() {
        total_len - 1
    } else {
        let parsed: u64 = end_s.parse().ok()?;
        parsed.min(total_len - 1)
    };
    if end < start {
        return Some(Err(()));
    }
    Some(Ok((start, end)))
}

pub fn write_http_bytes<W: Write>(
    stream: &mut W,
    status: &str,
    content_type: &str,
    body: &[u8],
    extra_headers: &str,
) {
    let header = format!(
        "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n{}Connection: close\r\n\r\n",
        status,
        content_type,
        body.len(),
        extra_headers
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

/// Streams a file from disk in 64 KiB chunks with HTTP `Range` (`206 Partial Content`) support.
pub fn stream_file_response<W: Write>(
    stream: &mut W,
    file_path: &Path,
    content_type: &str,
    range_hdr: Option<&str>,
    extra_headers: &str,
) -> io::Result<()> {
    let mut file = File::open(file_path)?;
    let total_len = file.metadata()?.len();

    let (status, start, end, range_header_line) = match parse_range_header(range_hdr, total_len) {
        Some(Err(())) => {
            let hdr = format!(
                "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{}\r\nContent-Length: 0\r\nAccept-Ranges: bytes\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n",
                total_len
            );
            stream.write_all(hdr.as_bytes())?;
            stream.flush()?;
            return Ok(());
        }
        Some(Ok((s, e))) => (
            "206 Partial Content",
            s,
            e,
            format!("Content-Range: bytes {}-{}/{}\r\n", s, e, total_len),
        ),
        None => ("200 OK", 0, total_len.saturating_sub(1), String::new()),
    };

    let content_len = if total_len == 0 { 0 } else { end - start + 1 };
    let header = format!(
        "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n{}{}Connection: close\r\n\r\n",
        status, content_type, content_len, range_header_line, extra_headers
    );
    stream.write_all(header.as_bytes())?;

    if content_len > 0 {
        file.seek(SeekFrom::Start(start))?;
        let mut remaining = content_len;
        let mut buf = vec![0u8; STREAM_CHUNK_BYTES];
        while remaining > 0 {
            let want = remaining.min(buf.len() as u64) as usize;
            let n = file.read(&mut buf[..want])?;
            if n == 0 {
                break;
            }
            stream.write_all(&buf[..n])?;
            remaining -= n as u64;
        }
    }
    stream.flush()?;
    Ok(())
}

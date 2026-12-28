use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use rand_core::{OsRng, RngCore};
use std::io::{Read, Write};

pub const BIH1_MAGIC: &[u8; 4] = b"BIH1";
pub const BIH1_HEADER_LEN: usize = 20; // 4 magic + 4 chunk_size BE + 12 salt_prefix
pub const BIH1_DEFAULT_CHUNK_SIZE: usize = 1024 * 1024; // 1 MiB
pub const BIH1_TAG_LEN: usize = 16;

fn build_chunk_nonce(salt_prefix: &[u8; 12], chunk_idx: u64) -> [u8; 12] {
    let mut nonce = [0u8; 12];
    nonce[..4].copy_from_slice(&salt_prefix[..4]);
    let base = u64::from_be_bytes([
        salt_prefix[4],
        salt_prefix[5],
        salt_prefix[6],
        salt_prefix[7],
        salt_prefix[8],
        salt_prefix[9],
        salt_prefix[10],
        salt_prefix[11],
    ]);
    nonce[4..12].copy_from_slice(&(base ^ chunk_idx).to_be_bytes());
    nonce
}

fn build_chunk_aad(chunk_idx: u64, is_final: bool) -> [u8; 13] {
    let mut aad = [0u8; 13];
    aad[..4].copy_from_slice(BIH1_MAGIC);
    aad[4..12].copy_from_slice(&chunk_idx.to_be_bytes());
    aad[12] = if is_final { 1 } else { 0 };
    aad
}

/// Generates a fresh 32-byte random key for either a package manifest or a single file DEK.
pub fn generate_hold_key() -> [u8; 32] {
    let mut key = [0u8; 32];
    OsRng.fill_bytes(&mut key);
    key
}

/// Computes the exact encrypted byte size of a `BIH1` stream given plaintext length and chunk size.
pub fn encrypted_hold_size(plain_len: u64, chunk_size: usize) -> u64 {
    let cs = chunk_size.max(1) as u64;
    let chunks = if plain_len == 0 {
        1
    } else {
        plain_len.div_ceil(cs)
    };
    BIH1_HEADER_LEN as u64 + plain_len + chunks * (4 + BIH1_TAG_LEN as u64)
}

/// Encrypts a reader stream into a `BIH1` chunked AEAD container written to `writer`.
/// Uses a random 12-byte salt prefix (or caller-provided deterministic salt for test vectors).
pub fn encrypt_hold_stream_with_salt<R: Read, W: Write>(
    key: &[u8; 32],
    salt_prefix: [u8; 12],
    chunk_size: usize,
    mut reader: R,
    mut writer: W,
) -> Result<u64, String> {
    if chunk_size == 0 || chunk_size > 16 * 1024 * 1024 {
        return Err("Invalid BIH1 chunk size".into());
    }
    let cipher = ChaCha20Poly1305::new(key.into());

    let mut header = [0u8; BIH1_HEADER_LEN];
    header[..4].copy_from_slice(BIH1_MAGIC);
    header[4..8].copy_from_slice(&(chunk_size as u32).to_be_bytes());
    header[8..20].copy_from_slice(&salt_prefix);
    writer.write_all(&header).map_err(|e| e.to_string())?;

    let mut cur = vec![0u8; chunk_size];
    let mut next = vec![0u8; chunk_size];
    let mut total_written = BIH1_HEADER_LEN as u64;

    let read_full = |r: &mut R, dst: &mut [u8]| -> Result<usize, String> {
        let mut filled = 0;
        while filled < dst.len() {
            match r.read(&mut dst[filled..]) {
                Ok(0) => break,
                Ok(n) => filled += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e.to_string()),
            }
        }
        Ok(filled)
    };

    let mut cur_len = read_full(&mut reader, &mut cur)?;
    let mut chunk_idx = 0u64;

    loop {
        let next_len = if cur_len == chunk_size {
            read_full(&mut reader, &mut next)?
        } else {
            0
        };
        let is_final = next_len == 0;
        let nonce_bytes = build_chunk_nonce(&salt_prefix, chunk_idx);
        let aad = build_chunk_aad(chunk_idx, is_final);
        let ct = cipher
            .encrypt(
                Nonce::from_slice(&nonce_bytes),
                Payload {
                    msg: &cur[..cur_len],
                    aad: &aad,
                },
            )
            .map_err(|_| "BIH1 chunk encryption failed".to_string())?;
        writer
            .write_all(&(ct.len() as u32).to_be_bytes())
            .map_err(|e| e.to_string())?;
        writer.write_all(&ct).map_err(|e| e.to_string())?;
        total_written += 4 + ct.len() as u64;

        if is_final {
            break;
        }
        std::mem::swap(&mut cur, &mut next);
        cur_len = next_len;
        chunk_idx += 1;
    }

    Ok(total_written)
}

pub fn encrypt_hold_stream<R: Read, W: Write>(
    key: &[u8; 32],
    chunk_size: usize,
    reader: R,
    writer: W,
) -> Result<u64, String> {
    let mut salt = [0u8; 12];
    OsRng.fill_bytes(&mut salt);
    encrypt_hold_stream_with_salt(key, salt, chunk_size, reader, writer)
}

/// Decrypts and authenticates a `BIH1` chunked AEAD stream into `writer`.
/// Enforces exact chunk ordering, non-truncation (`is_final` flag), and Poly1305 tag integrity.
pub fn decrypt_hold_stream<R: Read, W: Write>(
    key: &[u8; 32],
    mut reader: R,
    mut writer: W,
) -> Result<u64, String> {
    let mut header = [0u8; BIH1_HEADER_LEN];
    reader
        .read_exact(&mut header)
        .map_err(|_| "Truncated BIH1 header".to_string())?;
    if &header[..4] != BIH1_MAGIC {
        return Err("Invalid BIH1 magic header".into());
    }
    let chunk_size = u32::from_be_bytes([header[4], header[5], header[6], header[7]]) as usize;
    if chunk_size == 0 || chunk_size > 16 * 1024 * 1024 {
        return Err("Invalid BIH1 chunk size in header".into());
    }
    let mut salt_prefix = [0u8; 12];
    salt_prefix.copy_from_slice(&header[8..20]);

    let cipher = ChaCha20Poly1305::new(key.into());
    let mut chunk_idx = 0u64;
    let mut total_plain = 0u64;
    let max_ct_len = chunk_size + BIH1_TAG_LEN;

    let read_next_frame = |r: &mut R| -> Result<Option<Vec<u8>>, String> {
        let mut len_buf = [0u8; 4];
        let mut got = 0;
        while got < 4 {
            match r.read(&mut len_buf[got..]) {
                Ok(0) => {
                    if got == 0 {
                        return Ok(None);
                    }
                    return Err("Truncated BIH1 chunk length".into());
                }
                Ok(n) => got += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e.to_string()),
            }
        }
        let ct_len = u32::from_be_bytes(len_buf) as usize;
        if ct_len < BIH1_TAG_LEN || ct_len > max_ct_len {
            return Err("Invalid BIH1 chunk length".into());
        }
        let mut ct = vec![0u8; ct_len];
        r.read_exact(&mut ct)
            .map_err(|_| "Truncated BIH1 chunk payload".to_string())?;
        Ok(Some(ct))
    };

    let mut cur_ct = read_next_frame(&mut reader)?
        .ok_or_else(|| "BIH1 stream contains no chunks".to_string())?;

    loop {
        let next_ct = read_next_frame(&mut reader)?;
        let is_final = next_ct.is_none();
        let nonce_bytes = build_chunk_nonce(&salt_prefix, chunk_idx);
        let aad = build_chunk_aad(chunk_idx, is_final);
        let plain = cipher
            .decrypt(
                Nonce::from_slice(&nonce_bytes),
                Payload {
                    msg: &cur_ct,
                    aad: &aad,
                },
            )
            .map_err(|_| "BIH1 chunk authentication failed".to_string())?;
        writer.write_all(&plain).map_err(|e| e.to_string())?;
        total_plain += plain.len() as u64;

        match next_ct {
            None => break,
            Some(n) => {
                cur_ct = n;
                chunk_idx += 1;
            }
        }
    }

    Ok(total_plain)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn bih1_multi_chunk_roundtrip_empty_and_exact_boundary() {
        let key = [0x5Au8; 32];
        let salt = [0x10, 0x20, 0x30, 0x40, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x05];

        // Empty file
        let mut enc_empty = Vec::new();
        let enc_len = encrypt_hold_stream_with_salt(&key, salt, 16, Cursor::new(b""), &mut enc_empty).unwrap();
        assert_eq!(enc_len, encrypted_hold_size(0, 16));
        let mut dec_empty = Vec::new();
        let dec_len = decrypt_hold_stream(&key, Cursor::new(&enc_empty), &mut dec_empty).unwrap();
        assert_eq!(dec_len, 0);
        assert!(dec_empty.is_empty());

        // Exact chunk boundary (32 bytes with chunk_size = 16 -> 2 chunks)
        let exact = b"0123456789abcdefABCDEF0123456789";
        let mut enc_exact = Vec::new();
        let exact_enc_len = encrypt_hold_stream_with_salt(&key, salt, 16, Cursor::new(&exact[..]), &mut enc_exact).unwrap();
        assert_eq!(exact_enc_len, encrypted_hold_size(exact.len() as u64, 16));
        let mut dec_exact = Vec::new();
        decrypt_hold_stream(&key, Cursor::new(&enc_exact), &mut dec_exact).unwrap();
        assert_eq!(&dec_exact[..], &exact[..]);

        // Multi-chunk irregular payload
        let msg = b"BlueInk-BIH1-Streaming-AEAD-Cross-Language-Vector-2026!";
        let mut enc = Vec::new();
        encrypt_hold_stream_with_salt(&key, salt, 16, Cursor::new(&msg[..]), &mut enc).unwrap();
        assert_eq!(enc.len() as u64, encrypted_hold_size(msg.len() as u64, 16));

        let mut dec = Vec::new();
        decrypt_hold_stream(&key, Cursor::new(&enc), &mut dec).unwrap();
        assert_eq!(&dec[..], &msg[..]);

        // Wrong key fails
        let mut wrong_dec = Vec::new();
        assert!(decrypt_hold_stream(&[0x5Bu8; 32], Cursor::new(&enc), &mut wrong_dec).is_err());

        // Truncated last chunk fails (is_final AAD mismatch)
        let first_frame_len = u32::from_be_bytes([enc[20], enc[21], enc[22], enc[23]]) as usize;
        let truncated = &enc[..24 + first_frame_len];
        let mut trunc_dec = Vec::new();
        assert!(decrypt_hold_stream(&key, Cursor::new(truncated), &mut trunc_dec).is_err());

        // Chunk reordering fails
        let mut f0_end = 24 + first_frame_len;
        let f1_len = u32::from_be_bytes([enc[f0_end], enc[f0_end + 1], enc[f0_end + 2], enc[f0_end + 3]]) as usize;
        let f1_end = f0_end + 4 + f1_len;
        let mut reordered = Vec::new();
        reordered.extend_from_slice(&enc[..20]);
        reordered.extend_from_slice(&enc[f0_end..f1_end]);
        reordered.extend_from_slice(&enc[20..f0_end]);
        reordered.extend_from_slice(&enc[f1_end..]);
        let mut reord_dec = Vec::new();
        assert!(decrypt_hold_stream(&key, Cursor::new(&reordered), &mut reord_dec).is_err());

        // Tampered payload byte fails
        let mut tampered = enc.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 0x01;
        let mut tamp_dec = Vec::new();
        assert!(decrypt_hold_stream(&key, Cursor::new(&tampered), &mut tamp_dec).is_err());

        // Print deterministic vector for JS cross-language parity check
        println!("BIH1_VECTOR_HEX={}", hex::encode(&enc));
        f0_end += 0;
        let _ = f0_end;
    }
}

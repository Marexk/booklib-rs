use aes::Aes128;
use cbc::cipher::block_padding::NoPadding;
use cbc::cipher::{BlockDecryptMut, KeyIvInit};
use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use thiserror::Error;

type Aes128CbcDec = cbc::Decryptor<Aes128>;

#[derive(Debug, Error)]
pub enum AaxcError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Invalid hex key or IV: {0}")]
    Hex(#[from] hex::FromHexError),
    #[error("Key and IV must each be 16 bytes")]
    InvalidKeyIvSize,
    #[error("Malformed MP4/AAXC container: {0}")]
    MalformedContainer(String),
    #[error("AES-128-CBC sample decryption failed")]
    DecryptError,
    #[error("Operation cancelled by user")]
    Cancelled,
}

#[derive(Debug, Clone, Copy)]
pub struct AaxcResult {
    pub channels: u16,
    pub samples_decrypted: usize,
}

#[derive(Debug, Default)]
struct TrackSampleTable {
    audio_channels: u16,
    aavd_fourcc_offset: Option<u64>,
    adrm_box_offset: Option<u64>,
    sample_sizes: Vec<u32>,
    uniform_sample_size: u32,
    sample_count: u32,
    chunk_offsets: Vec<u64>,
    stsc_entries: Vec<(u32, u32)>, // (first_chunk_1based, samples_per_chunk)
}

/// Pure-Rust ISO BMFF / MP4 `.aaxc` to `.m4b` decryptor.
///
/// Copies the source `.aaxc` to `output_path`, parses the `moov` sample tables (`stsd`, `stsz`,
/// `stsc`, `stco`/`co64`), decrypts every encrypted audio sample in-place with AES-128-CBC
/// (16-byte aligned prefix per sample, trailing bytes untouched), rewrites `ftyp` -> `M4B `,
/// renames `aavd` -> `mp4a`, and neutralizes the `adrm` box to `free` without shifting any byte offsets.
pub fn decrypt_aaxc_to_m4b<F>(
    input_path: &Path,
    output_path: &Path,
    key_hex: &str,
    iv_hex: &str,
    cancel_flag: Arc<AtomicBool>,
    mut on_progress: F,
) -> Result<AaxcResult, AaxcError>
where
    F: FnMut(f64),
{
    let key = hex::decode(key_hex.trim())?;
    let iv = hex::decode(iv_hex.trim())?;
    if key.len() != 16 || iv.len() != 16 {
        return Err(AaxcError::InvalidKeyIvSize);
    }

    fs::copy(input_path, output_path)?;
    let mut file = OpenOptions::new().read(true).write(true).open(output_path)?;
    let file_len = file.metadata()?.len();

    let mut table = TrackSampleTable::default();
    let mut ftyp_brand_offset: Option<u64> = None;

    scan_boxes(&mut file, 0, file_len, &mut table, &mut ftyp_brand_offset)?;

    if table.chunk_offsets.is_empty() || table.stsc_entries.is_empty() {
        return Err(AaxcError::MalformedContainer(
            "No audio sample table (stco/stsc) found".into(),
        ));
    }

    // Build sample (offset, size) schedule from stsc + stco/co64 + stsz
    let total_samples = if table.uniform_sample_size > 0 {
        table.sample_count as usize
    } else {
        table.sample_sizes.len()
    };

    let mut sample_idx = 0usize;
    let num_chunks = table.chunk_offsets.len();
    let mut buf = Vec::new();

    for chunk_zero in 0..num_chunks {
        let chunk_one = (chunk_zero + 1) as u32;
        let samples_in_chunk = samples_per_chunk_for(&table.stsc_entries, chunk_one) as usize;
        let mut cursor = table.chunk_offsets[chunk_zero];

        for _ in 0..samples_in_chunk {
            if sample_idx >= total_samples {
                break;
            }
            if cancel_flag.load(Ordering::Relaxed) {
                drop(file);
                let _ = fs::remove_file(output_path);
                return Err(AaxcError::Cancelled);
            }

            let sample_size = if table.uniform_sample_size > 0 {
                table.uniform_sample_size as usize
            } else {
                table.sample_sizes[sample_idx] as usize
            };

            let aligned = sample_size & !15;
            if aligned > 0 {
                buf.resize(aligned, 0);
                file.seek(SeekFrom::Start(cursor))?;
                file.read_exact(&mut buf)?;

                let dec = Aes128CbcDec::new_from_slices(&key, &iv)
                    .map_err(|_| AaxcError::DecryptError)?;
                dec.decrypt_padded_mut::<NoPadding>(&mut buf)
                    .map_err(|_| AaxcError::DecryptError)?;

                file.seek(SeekFrom::Start(cursor))?;
                file.write_all(&buf)?;
            }

            cursor += sample_size as u64;
            sample_idx += 1;

            if sample_idx % 512 == 0 || sample_idx == total_samples {
                on_progress(sample_idx as f64 / total_samples.max(1) as f64);
            }
        }
    }

    // Patch container metadata in-place (preserving exact byte offsets)
    if let Some(off) = ftyp_brand_offset {
        file.seek(SeekFrom::Start(off))?;
        file.write_all(b"M4B ")?;
    }
    if let Some(off) = table.aavd_fourcc_offset {
        file.seek(SeekFrom::Start(off))?;
        file.write_all(b"mp4a")?;
    }
    if let Some(off) = table.adrm_box_offset {
        // Turn `adrm` box type into `free` box of identical length
        file.seek(SeekFrom::Start(off + 4))?;
        file.write_all(b"free")?;
    }

    file.flush()?;
    Ok(AaxcResult {
        channels: table.audio_channels,
        samples_decrypted: sample_idx,
    })
}

fn samples_per_chunk_for(entries: &[(u32, u32)], chunk_one_based: u32) -> u32 {
    let mut spc = 1;
    for &(first_chunk, count) in entries {
        if first_chunk <= chunk_one_based {
            spc = count;
        } else {
            break;
        }
    }
    spc
}

fn read_u16_be<R: Read>(r: &mut R) -> std::io::Result<u16> {
    let mut b = [0u8; 2];
    r.read_exact(&mut b)?;
    Ok(u16::from_be_bytes(b))
}

fn read_u32_be<R: Read>(r: &mut R) -> std::io::Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_be_bytes(b))
}

fn read_u64_be<R: Read>(r: &mut R) -> std::io::Result<u64> {
    let mut b = [0u8; 8];
    r.read_exact(&mut b)?;
    Ok(u64::from_be_bytes(b))
}

fn scan_boxes<R: Read + Seek>(
    r: &mut R,
    start: u64,
    end: u64,
    table: &mut TrackSampleTable,
    ftyp_brand_offset: &mut Option<u64>,
) -> Result<(), AaxcError> {
    let mut pos = start;
    while pos + 8 <= end {
        r.seek(SeekFrom::Start(pos))?;
        let size32 = read_u32_be(r)? as u64;
        let mut kind = [0u8; 4];
        r.read_exact(&mut kind)?;

        let (box_size, header_len) = if size32 == 1 {
            if pos + 16 > end {
                break;
            }
            (read_u64_be(r)?, 16u64)
        } else if size32 == 0 {
            (end - pos, 8u64)
        } else {
            (size32, 8u64)
        };

        if box_size < header_len || pos + box_size > end {
            break;
        }

        let payload_start = pos + header_len;
        let box_end = pos + box_size;

        match &kind {
            b"ftyp" => {
                *ftyp_brand_offset = Some(payload_start);
            }
            b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl" => {
                scan_boxes(r, payload_start, box_end, table, ftyp_brand_offset)?;
            }
            b"stsd" => {
                // FullBox: 4 bytes version/flags + 4 bytes entry_count
                if payload_start + 8 <= box_end {
                    parse_stsd(r, payload_start + 8, box_end, table)?;
                }
            }
            b"stsz" => {
                if payload_start + 12 <= box_end {
                    r.seek(SeekFrom::Start(payload_start + 4))?;
                    let uniform = read_u32_be(r)?;
                    let count = read_u32_be(r)?;
                    if table.sample_count == 0 {
                        table.uniform_sample_size = uniform;
                        table.sample_count = count;
                        if uniform == 0 {
                            let mut sizes = Vec::with_capacity(count as usize);
                            for _ in 0..count {
                                sizes.push(read_u32_be(r)?);
                            }
                            table.sample_sizes = sizes;
                        }
                    }
                }
            }
            b"stsc" => {
                if payload_start + 8 <= box_end {
                    r.seek(SeekFrom::Start(payload_start + 4))?;
                    let count = read_u32_be(r)?;
                    if table.stsc_entries.is_empty() {
                        let mut entries = Vec::with_capacity(count as usize);
                        for _ in 0..count {
                            let first_chunk = read_u32_be(r)?;
                            let spc = read_u32_be(r)?;
                            let _sdi = read_u32_be(r)?;
                            entries.push((first_chunk, spc));
                        }
                        table.stsc_entries = entries;
                    }
                }
            }
            b"stco" => {
                if payload_start + 8 <= box_end {
                    r.seek(SeekFrom::Start(payload_start + 4))?;
                    let count = read_u32_be(r)?;
                    if table.chunk_offsets.is_empty() {
                        let mut offsets = Vec::with_capacity(count as usize);
                        for _ in 0..count {
                            offsets.push(read_u32_be(r)? as u64);
                        }
                        table.chunk_offsets = offsets;
                    }
                }
            }
            b"co64" => {
                if payload_start + 8 <= box_end {
                    r.seek(SeekFrom::Start(payload_start + 4))?;
                    let count = read_u32_be(r)?;
                    if table.chunk_offsets.is_empty() {
                        let mut offsets = Vec::with_capacity(count as usize);
                        for _ in 0..count {
                            offsets.push(read_u64_be(r)?);
                        }
                        table.chunk_offsets = offsets;
                    }
                }
            }
            _ => {}
        }

        pos = box_end;
    }
    Ok(())
}

fn parse_stsd<R: Read + Seek>(
    r: &mut R,
    start: u64,
    end: u64,
    table: &mut TrackSampleTable,
) -> Result<(), AaxcError> {
    let mut pos = start;
    while pos + 8 <= end {
        r.seek(SeekFrom::Start(pos))?;
        let size = read_u32_be(r)? as u64;
        let mut kind = [0u8; 4];
        r.read_exact(&mut kind)?;
        if size < 8 || pos + size > end {
            break;
        }

        if &kind == b"aavd" || &kind == b"mp4a" {
            if &kind == b"aavd" {
                table.aavd_fourcc_offset = Some(pos + 4);
            }
            // AudioSampleEntry header is 28 bytes after the 8-byte box header:
            // reserved[6], data_ref_idx[2], reserved[8], channelcount[2], ...
            if pos + 8 + 28 <= pos + size {
                r.seek(SeekFrom::Start(pos + 8 + 16))?;
                table.audio_channels = read_u16_be(r)?;

                // Scan child boxes inside AudioSampleEntry for `adrm`
                let mut child = pos + 8 + 28;
                let entry_end = pos + size;
                while child + 8 <= entry_end {
                    r.seek(SeekFrom::Start(child))?;
                    let csize = read_u32_be(r)? as u64;
                    let mut ckind = [0u8; 4];
                    r.read_exact(&mut ckind)?;
                    if csize < 8 || child + csize > entry_end {
                        break;
                    }
                    if &ckind == b"adrm" {
                        table.adrm_box_offset = Some(child);
                    }
                    child += csize;
                }
            }
        }
        pos += size;
    }
    Ok(())
}

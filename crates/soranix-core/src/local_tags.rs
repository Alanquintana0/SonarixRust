use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use regex::Regex;
use serde::{Deserialize, Serialize};

pub const TAGS_V: u32 = 2;

pub const PLAYABLE_EXT: &[&str] = &[
    ".mp3", ".m4a", ".aac", ".flac", ".ogg", ".opus", ".wav", ".webm",
];
pub const UNSUPPORTED_EXT: &[&str] = &[".wma", ".ape", ".alac", ".aiff", ".aif", ".mpc", ".wv"];
pub const COVER_NAMES: &[&str] = &[
    "cover.jpg",
    "cover.jpeg",
    "cover.png",
    "folder.jpg",
    "folder.jpeg",
    "folder.png",
    "front.jpg",
    "front.png",
    "album.jpg",
    "album.png",
];

pub fn mime_by_ext(ext: &str) -> Option<&'static str> {
    match ext.to_ascii_lowercase().as_str() {
        ".mp3" => Some("audio/mpeg"),
        ".m4a" => Some("audio/mp4"),
        ".aac" => Some("audio/aac"),
        ".flac" => Some("audio/flac"),
        ".ogg" => Some("audio/ogg"),
        ".opus" => Some("audio/opus"),
        ".wav" => Some("audio/wav"),
        ".webm" => Some("audio/webm"),
        _ => None,
    }
}

pub fn is_playable_ext(ext: &str) -> bool {
    let lower = ext.to_ascii_lowercase();
    PLAYABLE_EXT.contains(&lower.as_str())
}

pub fn is_supported_or_known_ext(ext: &str) -> bool {
    let lower = ext.to_ascii_lowercase();
    PLAYABLE_EXT.contains(&lower.as_str()) || UNSUPPORTED_EXT.contains(&lower.as_str())
}

#[derive(Debug, Clone)]
pub struct EmbeddedCover {
    pub mime: String,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioTags {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub track: u32,
    pub year: u32,
    pub album_artist: String,
    pub disc: u32,
    pub comp: bool,
    pub v: u32,
    pub dur: u64,
    pub kbps: u32,
    pub khz: u32,
    pub fmt: String,
    pub playable: bool,
    pub has_cover: bool,
    pub folder_cover: String,
    #[serde(skip)]
    pub cover: Option<EmbeddedCover>,
    pub has_lrc: bool,
    pub has_lyrics: bool,
    #[serde(skip_serializing)]
    pub lyrics: String,
    pub mtime_ms: f64,
    pub size: u64,
}

#[derive(Default)]
struct RawMeta {
    title: String,
    artist: String,
    album: String,
    album_artist: String,
    track: u32,
    disc: u32,
    comp: bool,
    year: u32,
    dur: u64,
    kbps: u32,
    khz: u32,
    has_cover: bool,
    cover: Option<EmbeddedCover>,
    lyrics: String,
}

pub fn read_tags(file_path: &Path, want_cover: bool) -> std::io::Result<AudioTags> {
    let st = fs::metadata(file_path)?;
    let size = st.len();
    let mtime_ms = st
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0);

    let ext = file_path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy().to_ascii_lowercase()))
        .unwrap_or_default();
    let base = file_path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let dir = file_path.parent().unwrap_or_else(|| Path::new(""));
    let playable = is_playable_ext(&ext);

    let mut meta = RawMeta::default();
    if playable {
        if let Ok(mut fh) = File::open(file_path) {
            match ext.as_str() {
                ".mp3" => parse_mp3(&mut fh, size, want_cover, &mut meta),
                ".flac" => parse_flac(&mut fh, size, want_cover, &mut meta),
                ".wav" => parse_wav(&mut fh, size, &mut meta),
                ".m4a" | ".aac" => parse_mp4(&mut fh, size, want_cover, &mut meta),
                ".ogg" | ".opus" => parse_ogg(&mut fh, size, &mut meta),
                _ => {}
            }
        }
    }

    if meta.title.is_empty() {
        let dash_re = Regex::new(r"^(.+?)\s+-\s+(.+)$").unwrap();
        if let Some(caps) = dash_re.captures(&base) {
            if meta.artist.is_empty() {
                meta.artist = caps[1].trim().to_string();
            }
            meta.title = caps[2].trim().to_string();
        } else {
            meta.title = base.clone();
        }
    }

    let folder_cover = find_folder_cover(dir).unwrap_or_default();
    let has_lrc = dir.join(format!("{base}.lrc")).is_file();

    Ok(AudioTags {
        title: meta.title,
        artist: meta.artist,
        album: meta.album,
        track: meta.track,
        year: meta.year,
        album_artist: meta.album_artist,
        disc: meta.disc,
        comp: meta.comp,
        v: TAGS_V,
        dur: meta.dur,
        kbps: meta.kbps,
        khz: meta.khz,
        fmt: ext.trim_start_matches('.').to_ascii_uppercase(),
        playable,
        has_cover: meta.has_cover || !folder_cover.is_empty(),
        folder_cover,
        cover: meta.cover,
        has_lrc,
        has_lyrics: has_lrc || !meta.lyrics.is_empty(),
        lyrics: if want_cover { meta.lyrics } else { String::new() },
        mtime_ms,
        size,
    })
}

pub fn find_folder_cover(dir: &Path) -> Option<String> {
    for name in COVER_NAMES {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate.to_string_lossy().to_string());
        }
    }
    None
}

fn read_at(fh: &mut File, pos: u64, len: usize) -> std::io::Result<Vec<u8>> {
    fh.seek(SeekFrom::Start(pos))?;
    let mut buf = vec![0u8; len];
    let mut read = 0;
    while read < len {
        let n = fh.read(&mut buf[read..])?;
        if n == 0 {
            break;
        }
        read += n;
    }
    buf.truncate(read);
    Ok(buf)
}

fn syncsafe(b: &[u8]) -> usize {
    if b.len() < 4 {
        return 0;
    }
    (((b[0] & 0x7f) as usize) << 21)
        | (((b[1] & 0x7f) as usize) << 14)
        | (((b[2] & 0x7f) as usize) << 7)
        | ((b[3] & 0x7f) as usize)
}

fn u32_be(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

fn u32_le(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

fn u16_be(b: &[u8]) -> u16 {
    u16::from_be_bytes([b[0], b[1]])
}

fn decode_latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| b as char).collect()
}

fn decode_utf16(bytes: &[u8], big_endian: bool) -> String {
    let mut u16s = Vec::with_capacity(bytes.len() / 2);
    for chunk in bytes.as_chunks::<2>().0 {
        let w = if big_endian {
            u16::from_be_bytes([chunk[0], chunk[1]])
        } else {
            u16::from_le_bytes([chunk[0], chunk[1]])
        };
        u16s.push(w);
    }
    String::from_utf16_lossy(&u16s)
}

fn decode_id3_text(enc: u8, payload: &[u8]) -> String {
    let s = match enc {
        0 => decode_latin1(payload),
        1 => {
            if payload.len() >= 2 && payload[0] == 0xfe && payload[1] == 0xff {
                decode_utf16(&payload[2..], true)
            } else if payload.len() >= 2 && payload[0] == 0xff && payload[1] == 0xfe {
                decode_utf16(&payload[2..], false)
            } else {
                decode_utf16(payload, false)
            }
        }
        2 => decode_utf16(payload, true),
        3 => String::from_utf8_lossy(payload).to_string(),
        _ => String::from_utf8_lossy(payload).to_string(),
    };
    s.trim_end_matches('\0').trim().to_string()
}

fn find_id3_nul(buf: &[u8], start: usize, enc: u8) -> usize {
    if enc == 1 || enc == 2 {
        let mut i = start;
        while i + 1 < buf.len() {
            if buf[i] == 0 && buf[i + 1] == 0 {
                return i + 2;
            }
            i += 2;
        }
        buf.len()
    } else {
        for (idx, &b) in buf.iter().enumerate().skip(start) {
            if b == 0 {
                return idx + 1;
            }
        }
        buf.len()
    }
}

fn parse_mp3(fh: &mut File, size: u64, want_cover: bool, out: &mut RawMeta) {
    let Ok(head) = read_at(fh, 0, 10) else {
        return;
    };
    let mut audio_start: u64 = 0;

    if head.len() >= 10 && &head[0..3] == b"ID3" {
        let ver = head[3];
        let tag_size = syncsafe(&head[6..10]);
        audio_start = 10 + tag_size as u64;
        let cap = if want_cover {
            8 * 1024 * 1024
        } else {
            512 * 1024
        };
        let to_read = tag_size.min(cap);
        if let Ok(tag) = read_at(fh, 10, to_read) {
            let mut pos = 0;
            while pos + 10 <= tag.len() {
                let id_bytes = &tag[pos..pos + 4];
                if !id_bytes
                    .iter()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
                {
                    break;
                }
                let fsize = if ver == 4 {
                    syncsafe(&tag[pos + 4..pos + 8])
                } else {
                    u32_be(&tag[pos + 4..pos + 8]) as usize
                };
                if fsize == 0 || pos + 10 + fsize > tag.len() {
                    break;
                }
                let frame = &tag[pos + 10..pos + 10 + fsize];
                pos += 10 + fsize;

                if id_bytes == b"APIC" {
                    out.has_cover = true;
                    if want_cover && out.cover.is_none() && frame.len() > 4 {
                        let enc = frame[0];
                        let mut p = 1;
                        while p < frame.len() && frame[p] != 0 {
                            p += 1;
                        }
                        let mime_raw = decode_latin1(&frame[1..p]);
                        let mime = if mime_raw.is_empty() {
                            "image/jpeg".to_string()
                        } else {
                            mime_raw
                        };
                        let desc_start = (p + 2).min(frame.len());
                        let data_start = find_id3_nul(frame, desc_start, enc);
                        if data_start < frame.len() {
                            out.cover = Some(EmbeddedCover {
                                mime,
                                data: frame[data_start..].to_vec(),
                            });
                        }
                    }
                    continue;
                }

                if id_bytes == b"USLT" {
                    if want_cover && out.lyrics.is_empty() && frame.len() > 4 {
                        let enc = frame[0];
                        let text_start = find_id3_nul(frame, 4, enc);
                        if text_start < frame.len() {
                            out.lyrics = decode_id3_text(enc, &frame[text_start..]);
                        }
                    }
                    continue;
                }

                if frame.is_empty() {
                    continue;
                }
                let text = decode_id3_text(frame[0], &frame[1..]);
                match id_bytes {
                    b"TIT2" if out.title.is_empty() => out.title = text,
                    b"TPE1" if out.artist.is_empty() => out.artist = text,
                    b"TALB" if out.album.is_empty() => out.album = text,
                    b"TPE2" if out.album_artist.is_empty() => out.album_artist = text,
                    b"TRCK" if out.track == 0 => {
                        out.track = text.split('/').next().and_then(|s| s.parse().ok()).unwrap_or(0);
                    }
                    b"TPOS" if out.disc == 0 => {
                        out.disc = text.split('/').next().and_then(|s| s.parse().ok()).unwrap_or(0);
                    }
                    b"TCMP" => out.comp = text.trim() == "1",
                    b"TDRC" | b"TYER" if out.year == 0 => {
                        out.year = text.chars().take(4).collect::<String>().parse().unwrap_or(0);
                    }
                    _ => {}
                }
            }
        }
    }

    const BR_V1_L3: [u32; 16] = [
        0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0,
    ];
    const BR_V2_L3: [u32; 16] = [
        0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160, 0,
    ];
    const SR_V1: [u32; 3] = [44100, 48000, 32000];
    const SR_V2: [u32; 3] = [22050, 24000, 16000];
    const SR_V25: [u32; 3] = [11025, 12000, 8000];

    let probe_len = 16384usize.min(size.saturating_sub(audio_start) as usize);
    let Ok(b) = read_at(fh, audio_start, probe_len) else {
        return;
    };
    let mut i = 0;
    while i + 4 <= b.len() {
        if b[i] == 0xff && (b[i + 1] & 0xe0) == 0xe0 {
            let mpeg_ver = (b[i + 1] >> 3) & 3;
            let layer = (b[i + 1] >> 1) & 3;
            let br_idx = ((b[i + 2] >> 4) & 0x0f) as usize;
            let sr_idx = ((b[i + 2] >> 2) & 3) as usize;
            let sr_table = match mpeg_ver {
                3 => Some(&SR_V1),
                2 => Some(&SR_V2),
                0 => Some(&SR_V25),
                _ => None,
            };
            if layer == 1 && br_idx > 0 && br_idx < 15 && sr_idx < 3 {
                if let Some(sr_t) = sr_table {
                    let sr = sr_t[sr_idx];
                    let br = if mpeg_ver == 3 {
                        BR_V1_L3[br_idx]
                    } else {
                        BR_V2_L3[br_idx]
                    };
                    if br > 0 && sr > 0 {
                        out.khz = (sr as f64 / 1000.0).round() as u32;
                        out.kbps = br;
                        let mono = ((b[i + 3] >> 6) & 3) == 3;
                        let x_off = i
                            + 4
                            + if mpeg_ver == 3 {
                                if mono { 17 } else { 32 }
                            } else if mono {
                                9
                            } else {
                                17
                            };
                        let audio_bytes = size.saturating_sub(audio_start);
                        if x_off + 12 <= b.len()
                            && (&b[x_off..x_off + 4] == b"Xing" || &b[x_off..x_off + 4] == b"Info")
                        {
                            let flags = u32_be(&b[x_off + 4..x_off + 8]);
                            if (flags & 1) != 0 {
                                let frames = u32_be(&b[x_off + 8..x_off + 12]) as u64;
                                let spf = if mpeg_ver == 3 { 1152u64 } else { 576u64 };
                                out.dur =
                                    ((frames as f64 * spf as f64 / sr as f64) * 1000.0).round() as u64;
                                if out.dur > 1000 {
                                    out.kbps = ((audio_bytes * 8) as f64 / out.dur as f64).round() as u32;
                                }
                                return;
                            }
                        }
                        out.dur = ((audio_bytes * 8) as f64 / br as f64).round() as u64;
                        return;
                    }
                }
            }
        }
        i += 1;
    }
}

fn vorbis_tag(out: &mut RawMeta, key: &str, val: &str) {
    let k = key.to_ascii_uppercase();
    let v = val.trim();
    if v.is_empty() {
        return;
    }
    match k.as_str() {
        "TITLE" if out.title.is_empty() => out.title = v.to_string(),
        "ARTIST" => {
            if out.artist.is_empty() {
                out.artist = v.to_string();
            } else {
                out.artist.push_str(", ");
                out.artist.push_str(v);
            }
        }
        "ALBUM" if out.album.is_empty() => out.album = v.to_string(),
        "ALBUMARTIST" | "ALBUM ARTIST" if out.album_artist.is_empty() => {
            out.album_artist = v.to_string();
        }
        "TRACKNUMBER" if out.track == 0 => {
            out.track = v.split('/').next().and_then(|s| s.parse().ok()).unwrap_or(0);
        }
        "DISCNUMBER" if out.disc == 0 => {
            out.disc = v.split('/').next().and_then(|s| s.parse().ok()).unwrap_or(0);
        }
        "COMPILATION" => out.comp = v == "1",
        "DATE" | "YEAR" if out.year == 0 => {
            out.year = v.chars().take(4).collect::<String>().parse().unwrap_or(0);
        }
        "LYRICS" | "UNSYNCEDLYRICS" if out.lyrics.is_empty() => {
            out.lyrics = v.to_string();
        }
        _ => {}
    }
}

fn parse_vorbis_comment_block(b: &[u8], out: &mut RawMeta) {
    if b.len() < 8 {
        return;
    }
    let vlen = u32_le(&b[0..4]) as usize;
    let mut p = 4 + vlen;
    if p + 4 > b.len() {
        return;
    }
    let count = u32_le(&b[p..p + 4]) as usize;
    p += 4;
    for _ in 0..count {
        if p + 4 > b.len() {
            break;
        }
        let clen = u32_le(&b[p..p + 4]) as usize;
        p += 4;
        if p + clen > b.len() {
            break;
        }
        let entry = String::from_utf8_lossy(&b[p..p + clen]);
        p += clen;
        if let Some((k, v)) = entry.split_once('=') {
            vorbis_tag(out, k, v);
        }
    }
}

fn parse_flac(fh: &mut File, size: u64, want_cover: bool, out: &mut RawMeta) {
    let mut start: u64 = 0;
    for _ in 0..4 {
        let Ok(id3) = read_at(fh, start, 10) else {
            return;
        };
        if id3.len() == 10 && &id3[0..3] == b"ID3" {
            let footer = if (id3[5] & 0x10) != 0 { 10 } else { 0 };
            start += 10 + syncsafe(&id3[6..10]) as u64 + footer;
        } else {
            break;
        }
    }

    let Ok(sig) = read_at(fh, start, 4) else {
        return;
    };
    if sig != b"fLaC" {
        return;
    }
    let mut pos = start + 4;
    for _ in 0..64 {
        let Ok(bh) = read_at(fh, pos, 4) else {
            break;
        };
        if bh.len() < 4 {
            break;
        }
        let last = (bh[0] & 0x80) != 0;
        let btype = bh[0] & 0x7f;
        let len = ((bh[1] as usize) << 16) | ((bh[2] as usize) << 8) | (bh[3] as usize);
        pos += 4;

        if btype == 0 && len >= 18 {
            if let Ok(b) = read_at(fh, pos, 18) {
                if b.len() >= 18 {
                    let sr = ((b[10] as u32) << 12) | ((b[11] as u32) << 4) | ((b[12] as u32) >> 4);
                    let total_samples =
                        (((b[13] & 0x0f) as u64) << 32) | (u32_be(&b[14..18]) as u64);
                    if sr > 0 {
                        out.khz = (sr as f64 / 1000.0).round() as u32;
                        out.dur = ((total_samples as f64 / sr as f64) * 1000.0).round() as u64;
                        if out.dur > 0 {
                            let audio_bytes = size.saturating_sub(start);
                            out.kbps = ((audio_bytes * 8) as f64 / out.dur as f64).round() as u32;
                        }
                    }
                }
            }
        } else if btype == 4 && len < 1024 * 1024 {
            if let Ok(b) = read_at(fh, pos, len) {
                parse_vorbis_comment_block(&b, out);
            }
        } else if btype == 6 {
            out.has_cover = true;
            if want_cover && out.cover.is_none() && len < 10 * 1024 * 1024 {
                if let Ok(b) = read_at(fh, pos, len) {
                    if b.len() >= 32 {
                        let mlen = u32_be(&b[4..8]) as usize;
                        if 8 + mlen + 4 <= b.len() {
                            let mime = String::from_utf8_lossy(&b[8..8 + mlen]).to_string();
                            let dlen_pos = 8 + mlen;
                            let dlen = u32_be(&b[dlen_pos..dlen_pos + 4]) as usize;
                            let ilen_pos = dlen_pos + 4 + dlen + 16;
                            if ilen_pos + 4 <= b.len() {
                                let ilen = u32_be(&b[ilen_pos..ilen_pos + 4]) as usize;
                                let istart = ilen_pos + 4;
                                if istart + ilen <= b.len() {
                                    out.cover = Some(EmbeddedCover {
                                        mime,
                                        data: b[istart..istart + ilen].to_vec(),
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }

        pos += len as u64;
        if last {
            break;
        }
    }
}

fn parse_wav(fh: &mut File, size: u64, out: &mut RawMeta) {
    let Ok(b) = read_at(fh, 0, 4096.min(size as usize)) else {
        return;
    };
    if b.len() < 12 || &b[0..4] != b"RIFF" || &b[8..12] != b"WAVE" {
        return;
    }
    let mut pos = 12usize;
    let mut byte_rate = 0u32;
    let mut data_size = 0u32;
    while pos + 8 <= b.len() {
        let id = &b[pos..pos + 4];
        let len = u32_le(&b[pos + 4..pos + 8]) as usize;
        pos += 8;
        if id == b"fmt " && pos + 12 <= b.len() {
            let sr = u32_le(&b[pos + 4..pos + 8]);
            byte_rate = u32_le(&b[pos + 8..pos + 12]);
            if sr > 0 {
                out.khz = (sr as f64 / 1000.0).round() as u32;
            }
            if byte_rate > 0 {
                out.kbps = ((byte_rate as f64 * 8.0) / 1000.0).round() as u32;
            }
        } else if id == b"data" {
            data_size = len as u32;
            break;
        }
        pos += len + (len & 1);
    }
    if byte_rate > 0 && data_size > 0 {
        out.dur = ((data_size as f64 / byte_rate as f64) * 1000.0).round() as u64;
    }
}

fn parse_mp4(fh: &mut File, size: u64, want_cover: bool, out: &mut RawMeta) {
    walk_mp4_atoms(fh, size, 0, size, 0, want_cover, out);
}

fn walk_mp4_atoms(
    fh: &mut File,
    file_size: u64,
    start: u64,
    end: u64,
    depth: u32,
    want_cover: bool,
    out: &mut RawMeta,
) {
    if depth > 8 {
        return;
    }
    let mut pos = start;
    while pos + 8 <= end {
        let Ok(ah) = read_at(fh, pos, 16.min((end - pos) as usize)) else {
            break;
        };
        if ah.len() < 8 {
            break;
        }
        let len32 = u32_be(&ah[0..4]) as u64;
        let name = &ah[4..8];
        let mut hdr = 8u64;
        let len = if len32 == 1 {
            if ah.len() < 16 {
                break;
            }
            hdr = 16;
            u64::from_be_bytes(ah[8..16].try_into().unwrap())
        } else if len32 == 0 {
            end - pos
        } else {
            len32
        };
        if len < hdr || pos + len > end {
            break;
        }
        let body = pos + hdr;
        let next = pos + len;

        match name {
            b"moov" | b"udta" | b"ilst" | b"trak" | b"mdia" | b"minf" | b"stbl" => {
                walk_mp4_atoms(fh, file_size, body, next, depth + 1, want_cover, out);
            }
            b"meta" => {
                if body + 4 < next {
                    walk_mp4_atoms(fh, file_size, body + 4, next, depth + 1, want_cover, out);
                }
            }
            b"mvhd" => {
                if let Ok(b) = read_at(fh, body, 32.min((next - body) as usize)) {
                    if !b.is_empty() {
                        let ver = b[0];
                        let (ts, dur) = if ver == 1 && b.len() >= 32 {
                            (
                                u32_be(&b[20..24]) as u64,
                                u64::from_be_bytes(b[24..32].try_into().unwrap()),
                            )
                        } else if b.len() >= 20 {
                            (u32_be(&b[12..16]) as u64, u32_be(&b[16..20]) as u64)
                        } else {
                            (0, 0)
                        };
                        if ts > 0 && dur > 0 {
                            out.dur = ((dur as f64 / ts as f64) * 1000.0).round() as u64;
                            if out.dur > 0 {
                                out.kbps = ((file_size * 8) as f64 / out.dur as f64).round() as u32;
                            }
                        }
                    }
                }
            }
            b"stsd" if next - body > 40 => {
                if let Ok(b) = read_at(fh, body + 8, 36) {
                    if b.len() >= 26 {
                        let sr = u16_be(&b[24..26]) as u32;
                        if (8000..=192000).contains(&sr) {
                            out.khz = (sr as f64 / 1000.0).round() as u32;
                        }
                    }
                }
            }
            _ if depth >= 2 => {
                let dlen = (next - body) as usize;
                if name == b"covr" && dlen > 16 {
                    out.has_cover = true;
                    if want_cover && out.cover.is_none() && dlen < 10 * 1024 * 1024 {
                        if let Ok(b) = read_at(fh, body, dlen) {
                            if b.len() > 16 && &b[4..8] == b"data" {
                                let dtype = u32_be(&b[8..12]);
                                let mime = if dtype == 14 {
                                    "image/png"
                                } else {
                                    "image/jpeg"
                                };
                                out.cover = Some(EmbeddedCover {
                                    mime: mime.to_string(),
                                    data: b[16..].to_vec(),
                                });
                            }
                        }
                    }
                } else if dlen > 16 && dlen < 256 * 1024 {
                    if let Ok(b) = read_at(fh, body, dlen) {
                        if b.len() > 16 && &b[4..8] == b"data" {
                            let payload = &b[16..];
                            match name {
                                b"trkn" if payload.len() >= 4 && out.track == 0 => {
                                    out.track = u16_be(&payload[2..4]) as u32;
                                }
                                b"disk" if payload.len() >= 4 && out.disc == 0 => {
                                    out.disc = u16_be(&payload[2..4]) as u32;
                                }
                                b"cpil" if !payload.is_empty() => {
                                    out.comp = payload[0] == 1;
                                }
                                b"\xa9nam" if out.title.is_empty() => {
                                    out.title = String::from_utf8_lossy(payload).trim().to_string();
                                }
                                b"\xa9ART" if out.artist.is_empty() => {
                                    out.artist = String::from_utf8_lossy(payload).trim().to_string();
                                }
                                b"\xa9alb" if out.album.is_empty() => {
                                    out.album = String::from_utf8_lossy(payload).trim().to_string();
                                }
                                b"aART" if out.album_artist.is_empty() => {
                                    out.album_artist =
                                        String::from_utf8_lossy(payload).trim().to_string();
                                }
                                b"\xa9day" if out.year == 0 => {
                                    let s = String::from_utf8_lossy(payload);
                                    out.year = s
                                        .trim()
                                        .chars()
                                        .take(4)
                                        .collect::<String>()
                                        .parse()
                                        .unwrap_or(0);
                                }
                                b"\xa9lyr" if want_cover && out.lyrics.is_empty() => {
                                    out.lyrics = String::from_utf8_lossy(payload).trim().to_string();
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        pos = next;
    }
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn rfind_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).rposition(|w| w == needle)
}

fn parse_ogg(fh: &mut File, size: u64, out: &mut RawMeta) {
    let head_len = 65536usize.min(size as usize);
    let Ok(head) = read_at(fh, 0, head_len) else {
        return;
    };
    if head.len() < 32 || &head[0..4] != b"OggS" {
        return;
    }

    let is_opus = find_bytes(&head, b"OpusHead").is_some();
    let mut sr = 48000u32;
    if is_opus {
        out.khz = 48;
    } else if let Some(vi) = find_bytes(&head, b"\x01vorbis") {
        if vi + 16 <= head.len() {
            sr = u32_le(&head[vi + 12..vi + 16]).max(1);
            if sr == 0 {
                sr = 44100;
            }
            out.khz = (sr as f64 / 1000.0).round() as u32;
        }
    }

    let comment_start = if let Some(idx) = find_bytes(&head, b"OpusTags") {
        Some(idx + 8)
    } else {
        find_bytes(&head, b"\x03vorbis").map(|idx| idx + 7)
    };
    if let Some(cs) = comment_start {
        if cs < head.len() {
            parse_vorbis_comment_block(&head[cs..], out);
        }
    }

    let tail_len = 65536usize.min(size as usize);
    let tail_pos = size.saturating_sub(tail_len as u64);
    if let Ok(tail) = read_at(fh, tail_pos, tail_len) {
        if let Some(last_ogg) = rfind_bytes(&tail, b"OggS") {
            if last_ogg + 14 <= tail.len() && sr > 0 {
                let gran = u64::from_le_bytes(tail[last_ogg + 6..last_ogg + 14].try_into().unwrap());
                if gran > 0 && gran < 0xffffffffffffffff {
                    out.dur = ((gran as f64 / sr as f64) * 1000.0).round() as u64;
                    if out.dur > 0 {
                        out.kbps = ((size * 8) as f64 / out.dur as f64).round() as u32;
                    }
                }
            }
        }
    }
}

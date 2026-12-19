use std::fs;

use soranix_core::local_tags::read_tags;

fn syncsafe_bytes(n: usize) -> [u8; 4] {
    [
        ((n >> 21) & 0x7f) as u8,
        ((n >> 14) & 0x7f) as u8,
        ((n >> 7) & 0x7f) as u8,
        (n & 0x7f) as u8,
    ]
}

fn id3_text_frame(id: &[u8; 4], enc: u8, payload: &[u8], v4: bool) -> Vec<u8> {
    let fsize = 1 + payload.len();
    let sz_bytes = if v4 {
        syncsafe_bytes(fsize)
    } else {
        (fsize as u32).to_be_bytes()
    };
    let mut out = Vec::new();
    out.extend_from_slice(id);
    out.extend_from_slice(&sz_bytes);
    out.extend_from_slice(&[0, 0]);
    out.push(enc);
    out.extend_from_slice(payload);
    out
}

#[test]
fn test_mp3_id3v23_tags_cover_lyrics_and_cbr() {
    let dir = tempfile::tempdir().unwrap();
    let mp3 = dir.path().join("track.mp3");

    let mut frames = Vec::new();
    frames.extend(id3_text_frame(b"TIT2", 3, b"Neon Lights", false));
    frames.extend(id3_text_frame(b"TPE1", 3, b"Synth Artist", false));
    frames.extend(id3_text_frame(b"TALB", 3, b"Night Drive", false));
    frames.extend(id3_text_frame(b"TRCK", 3, b"3/12", false));
    frames.extend(id3_text_frame(b"TDRC", 3, b"2024", false));

    // APIC frame (UTF-8, image/png, type 3, empty desc, fake PNG bytes)
    let mut apic_body = vec![3u8];
    apic_body.extend_from_slice(b"image/png\0");
    apic_body.push(3);
    apic_body.push(0);
    apic_body.extend_from_slice(&[0x89, b'P', b'N', b'G', 1, 2, 3, 4]);
    frames.extend_from_slice(b"APIC");
    frames.extend_from_slice(&(apic_body.len() as u32).to_be_bytes());
    frames.extend_from_slice(&[0, 0]);
    frames.extend_from_slice(&apic_body);

    // USLT frame
    let mut uslt_body = vec![3u8, b'e', b'n', b'g', 0];
    uslt_body.extend_from_slice(b"Line one\nLine two");
    frames.extend_from_slice(b"USLT");
    frames.extend_from_slice(&(uslt_body.len() as u32).to_be_bytes());
    frames.extend_from_slice(&[0, 0]);
    frames.extend_from_slice(&uslt_body);

    let mut file_bytes = Vec::new();
    file_bytes.extend_from_slice(b"ID3");
    file_bytes.extend_from_slice(&[3, 0, 0]);
    file_bytes.extend_from_slice(&syncsafe_bytes(frames.len()));
    file_bytes.extend_from_slice(&frames);

    // Valid MPEG-1 Layer III 128 kbps 44.1 kHz frame header: FF FB 90 00
    file_bytes.extend_from_slice(&[0xff, 0xfb, 0x90, 0x00]);
    file_bytes.resize(file_bytes.len() + 16000, 0);

    fs::write(&mp3, &file_bytes).unwrap();

    let tags = read_tags(&mp3, true).unwrap();
    assert_eq!(tags.title, "Neon Lights");
    assert_eq!(tags.artist, "Synth Artist");
    assert_eq!(tags.album, "Night Drive");
    assert_eq!(tags.track, 3);
    assert_eq!(tags.year, 2024);
    assert_eq!(tags.kbps, 128);
    assert_eq!(tags.khz, 44);
    assert!(tags.has_cover);
    assert_eq!(tags.cover.as_ref().unwrap().mime, "image/png");
    assert!(tags.has_lyrics);
    assert_eq!(tags.lyrics, "Line one\nLine two");
}

#[test]
fn test_flac_vorbis_comments_and_picture() {
    let dir = tempfile::tempdir().unwrap();
    let flac = dir.path().join("song.flac");

    let mut out = Vec::new();
    out.extend_from_slice(b"fLaC");

    // STREAMINFO block (type 0, 34 bytes): 44100 Hz, 441000 samples => 10s
    let mut si = [0u8; 34];
    let sr: u32 = 44100;
    si[10] = (sr >> 12) as u8;
    si[11] = (sr >> 4) as u8;
    si[12] = ((sr & 0x0f) << 4) as u8;
    let samples: u32 = 441000;
    si[14..18].copy_from_slice(&samples.to_be_bytes());
    out.push(0);
    out.extend_from_slice(&[0, 0, 34]);
    out.extend_from_slice(&si);

    // VORBIS_COMMENT block (type 4, last = true)
    let mut vc = Vec::new();
    let vendor = b"soranix";
    vc.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
    vc.extend_from_slice(vendor);
    let comments = [
        "TITLE=Crystal",
        "ARTIST=Alpha",
        "ARTIST=Beta",
        "ALBUM ARTIST=Various",
        "ALBUM=Glass",
        "TRACKNUMBER=5",
        "DISCNUMBER=2",
        "COMPILATION=1",
        "DATE=2023-05-01",
    ];
    vc.extend_from_slice(&(comments.len() as u32).to_le_bytes());
    for c in comments {
        vc.extend_from_slice(&(c.len() as u32).to_le_bytes());
        vc.extend_from_slice(c.as_bytes());
    }
    let vc_len = vc.len();
    out.push(0x80 | 4);
    out.extend_from_slice(&[(vc_len >> 16) as u8, (vc_len >> 8) as u8, vc_len as u8]);
    out.extend_from_slice(&vc);

    fs::write(&flac, &out).unwrap();
    let tags = read_tags(&flac, false).unwrap();
    assert_eq!(tags.title, "Crystal");
    assert_eq!(tags.artist, "Alpha, Beta");
    assert_eq!(tags.album_artist, "Various");
    assert_eq!(tags.album, "Glass");
    assert_eq!(tags.track, 5);
    assert_eq!(tags.disc, 2);
    assert!(tags.comp);
    assert_eq!(tags.year, 2023);
    assert_eq!(tags.khz, 44);
    assert_eq!(tags.dur, 10000);
}

#[test]
fn test_wav_m4a_ogg_and_filename_fallback() {
    let dir = tempfile::tempdir().unwrap();

    // Bare WAV with filename fallback
    let wav = dir.path().join("One - Song.wav");
    let mut wb = Vec::new();
    wb.extend_from_slice(b"RIFF");
    wb.extend_from_slice(&36u32.to_le_bytes());
    wb.extend_from_slice(b"WAVE");
    wb.extend_from_slice(b"fmt ");
    wb.extend_from_slice(&16u32.to_le_bytes());
    let mut fmt = [0u8; 16];
    fmt[4..8].copy_from_slice(&48000u32.to_le_bytes());
    fmt[8..12].copy_from_slice(&192000u32.to_le_bytes());
    wb.extend_from_slice(&fmt);
    wb.extend_from_slice(b"data");
    wb.extend_from_slice(&192000u32.to_le_bytes());
    wb.resize(wb.len() + 100, 0);
    fs::write(&wav, &wb).unwrap();

    let wt = read_tags(&wav, false).unwrap();
    assert_eq!(wt.artist, "One");
    assert_eq!(wt.title, "Song");
    assert_eq!(wt.khz, 48);
    assert_eq!(wt.kbps, 1536);
    assert_eq!(wt.dur, 1000);

    // M4A with moov/udta/meta/ilst
    let m4a = dir.path().join("apple.m4a");
    let atom = |name: &[u8; 4], body: &[u8]| -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(&((8 + body.len()) as u32).to_be_bytes());
        v.extend_from_slice(name);
        v.extend_from_slice(body);
        v
    };
    let data_atom = |dtype: u32, payload: &[u8]| -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(&dtype.to_be_bytes());
        b.extend_from_slice(&0u32.to_be_bytes());
        b.extend_from_slice(payload);
        atom(b"data", &b)
    };
    let mut ilst_body = Vec::new();
    ilst_body.extend(atom(b"\xa9nam", &data_atom(1, b"Fruit")));
    ilst_body.extend(atom(b"\xa9ART", &data_atom(1, b"Orchard")));
    ilst_body.extend(atom(b"trkn", &data_atom(0, &[0, 0, 0, 7, 0, 10])));
    let mut meta_body = vec![0u8; 4];
    meta_body.extend(atom(b"ilst", &ilst_body));
    let mut mvhd_body = vec![0u8; 20];
    mvhd_body[12..16].copy_from_slice(&1000u32.to_be_bytes());
    mvhd_body[16..20].copy_from_slice(&5000u32.to_be_bytes());
    let mut moov_body = Vec::new();
    moov_body.extend(atom(b"mvhd", &mvhd_body));
    moov_body.extend(atom(b"udta", &atom(b"meta", &meta_body)));
    let m4a_bytes = atom(b"moov", &moov_body);
    fs::write(&m4a, &m4a_bytes).unwrap();
    let mt = read_tags(&m4a, false).unwrap();
    assert_eq!(mt.title, "Fruit");
    assert_eq!(mt.artist, "Orchard");
    assert_eq!(mt.track, 7);
    assert_eq!(mt.dur, 5000);

    // OGG Opus
    let opus = dir.path().join("voice.opus");
    let mut ob = Vec::new();
    ob.extend_from_slice(b"OggS");
    ob.extend_from_slice(&[0u8; 2]);
    ob.extend_from_slice(&(48000u64 * 3).to_le_bytes());
    ob.resize(32, 0);
    ob.extend_from_slice(b"OpusHead");
    ob.extend_from_slice(b"OpusTags");
    ob.extend_from_slice(&4u32.to_le_bytes());
    ob.extend_from_slice(b"opus");
    ob.extend_from_slice(&1u32.to_le_bytes());
    let tag = b"TITLE=Podcast Ep";
    ob.extend_from_slice(&(tag.len() as u32).to_le_bytes());
    ob.extend_from_slice(tag);
    fs::write(&opus, &ob).unwrap();
    let ot = read_tags(&opus, false).unwrap();
    assert_eq!(ot.title, "Podcast Ep");
    assert_eq!(ot.khz, 48);
    assert_eq!(ot.dur, 3000);
}

#[tokio::test]
async fn native_proxy_only_serves_registered_streams() {
    use soranix_core::http_server::{start_media_server, StreamProxyRegistry};
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let server = start_media_server(StreamProxyRegistry::new(), client.clone())
        .await
        .unwrap();
    for path in ["/", "/index.html", "/local/file", "/proxy/stream/unknown"] {
        let url = format!("http://{}{path}", server.addr);
        assert_eq!(client.get(url).send().await.unwrap().status(), 404);
    }
    let url = format!("http://{}/proxy/stream/unknown", server.addr);
    assert_eq!(
        client
            .get(url)
            .header("Host", "invalid.example")
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::BAD_REQUEST
    );
}

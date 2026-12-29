//! A library symbol's embedded image is written as a picture file beside
//! the `.snxsym`, named by its content (#108).

mod common;
use common::{Tmp, run};
use std::ffi::OsStr;
use std::io::Write;
use std::path::{Path, PathBuf};

/// A 1 x 1, 24 bpp bitmap, made a PNG the converter places as it is.
fn png() -> Vec<u8> {
    let mut b = vec![0u8; 58];
    b[0..2].copy_from_slice(b"BM");
    b[2..6].copy_from_slice(&58u32.to_le_bytes());
    b[10..14].copy_from_slice(&54u32.to_le_bytes());
    b[14..18].copy_from_slice(&40u32.to_le_bytes());
    b[18..22].copy_from_slice(&1i32.to_le_bytes());
    b[22..26].copy_from_slice(&1i32.to_le_bytes());
    b[26..28].copy_from_slice(&1u16.to_le_bytes());
    b[28..30].copy_from_slice(&24u16.to_le_bytes());
    altium_format::sch_image_png::bmp_to_png(&b).expect("a PNG")
}

/// `data` as a zlib stream of one stored (uncompressed) block.
fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let len = u16::try_from(data.len()).expect("a short payload");
    let mut z = vec![0x78, 0x01, 0x01];
    z.extend(len.to_le_bytes());
    z.extend((!len).to_le_bytes());
    z.extend(data);
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in data {
        a = (a + u32::from(byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    z.extend(((b << 16) | a).to_be_bytes());
    z
}

/// Length-prefixed, NUL-ended text records, as the library streams hold.
fn records(recs: &[&str]) -> Vec<u8> {
    let mut s = Vec::new();
    for rec in recs {
        let mut payload = rec.as_bytes().to_vec();
        payload.push(0);
        s.extend((payload.len() as u32).to_le_bytes());
        s.extend(payload);
    }
    s
}

/// The library's `Storage` stream holding `picture` as the row `name`.
fn storage(name: &str, picture: &[u8]) -> Vec<u8> {
    let compressed = zlib_stored(picture);
    let mut row = vec![0xD0, name.len() as u8];
    row.extend(name.as_bytes());
    row.extend((compressed.len() as i32).to_le_bytes());
    row.extend(compressed);
    let mut s = records(&["|HEADER=Icon storage|Weight=1|"]);
    s.extend((0x0100_0000u32 | row.len() as u32).to_le_bytes());
    s.extend(row);
    s
}

/// A library at `path` with one symbol LOGO holding one embedded image.
fn library(path: &Path, picture: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut file = cfb::create(path).unwrap();
    let mut put = |name: &str, bytes: &[u8]| {
        file.create_stream(name).unwrap().write_all(bytes).unwrap();
    };
    put(
        "/FileHeader",
        &records(&["|HEADER=test|CompCount=1|LibRef0=LOGO|"]),
    );
    put("/Storage", &storage("C:\\logo.png", picture));
    file.create_storage("/LOGO").unwrap();
    file.create_stream("/LOGO/Data")
        .unwrap()
        .write_all(&records(&[
            "|RECORD=1|LibReference=LOGO|PartCount=2|",
            "|RECORD=30|OwnerIndex=0|OwnerPartId=1|Location.X=0|Location.Y=0|\
             Corner.X=100|Corner.Y=50|EmbedImage=T|FileName=C:\\logo.png|",
        ]))
        .unwrap();
    file.flush().unwrap();
}

/// Convert `lib` into `out`; the exit code and the files listed.
fn convert(lib: &Path, out: &Path, force: bool) -> (Option<i32>, Vec<PathBuf>, String) {
    let mut args = vec![lib.as_os_str(), OsStr::new("-o"), out.as_os_str()];
    args.push(OsStr::new("--json"));
    if force {
        args.push(OsStr::new("--force"));
    }
    let o = run(&args);
    let stdout = String::from_utf8(o.stdout).unwrap();
    let summary: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    let files = (summary["files"].as_array().unwrap().iter())
        .map(|f| PathBuf::from(f.as_str().unwrap()))
        .collect();
    (o.status.code(), files, stdout)
}

#[test]
fn a_symbol_picture_is_written_beside_its_library() {
    let dir = Tmp::new();
    let lib = dir.0.join("src").join("Logos.SchLib");
    let picture = png();
    library(&lib, &picture);

    let out = dir.0.join("out");
    let (code, files, stdout) = convert(&lib, &out, false);
    assert_eq!(code, Some(0), "{stdout}");
    assert_eq!(files.len(), 2, "{stdout}");
    // The library first, then its picture.
    assert_eq!(
        files[0].extension().and_then(|e| e.to_str()),
        Some("snxsym")
    );
    let rel = files[1]
        .strip_prefix(out.canonicalize().unwrap())
        .unwrap_or(&files[1]);
    let rel = rel.to_string_lossy().replace('\\', "/");
    assert!(rel.contains("assets/images/"), "{rel}");
    assert!(rel.ends_with(".png"), "{rel}");
    assert_eq!(std::fs::read(&files[1]).unwrap(), picture);
    let name = files[1].file_name().unwrap().to_string_lossy().into_owned();
    let symbols = std::fs::read_to_string(&files[0]).unwrap();
    assert!(symbols.contains(&name), "the symbol names its picture");

    // A different file already at that path stops the run unless --force.
    let again = dir.0.join("again");
    let taken = again.join("assets").join("images").join(&name);
    std::fs::create_dir_all(taken.parent().unwrap()).unwrap();
    std::fs::write(&taken, b"other").unwrap();
    let (code, _, stdout) = convert(&lib, &again, false);
    assert_ne!(code, Some(0), "{stdout}");
    assert_eq!(std::fs::read(&taken).unwrap(), b"other");
    let (code, _, stdout) = convert(&lib, &again, true);
    assert_eq!(code, Some(0), "{stdout}");
    assert_eq!(std::fs::read(&taken).unwrap(), picture);
}

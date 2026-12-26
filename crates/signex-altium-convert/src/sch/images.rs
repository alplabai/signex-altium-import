//! Images on a sheet (#92): each image record becomes a Signex image and
//! its picture a file under the project's `assets/images/`, which the
//! caller writes. What Signex cannot carry is reported: a linked image
//! (its file is not read), an image with no usable picture, a turned one
//! (a Signex image never turns), and a preview used for the picture.

use altium_format::sch::Pt;
use altium_format::sch_image::{Picture, PictureKind, SchImage as SourceImage};
use altium_format::sch_image_png::bmp_to_png;
use signex_types::image_asset::{IMAGE_ASSET_DIR, check_image};
use signex_types::schematic::{SchDrawing, SchImage, SchematicSheet};
use uuid::Uuid;

use super::Frame;
use crate::report::Report;

/// An image file the sheet refers to, for the caller to write under the
/// project root at `path`.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageAsset {
    pub path: String,
    pub bytes: Vec<u8>,
}

/// Place each image of `images` on `sheet`; the files to write come back.
pub(crate) fn add_images(
    images: &[SourceImage],
    frame: &Frame,
    sheet: &mut SchematicSheet,
    report: &mut Report,
) -> Vec<ImageAsset> {
    let mut assets: Vec<ImageAsset> = Vec::new();
    for image in images {
        let name = shown_name(&image.file_name);
        let detail = serde_json::json!({ "file": name });
        if !image.embedded {
            report.warn_detail(
                "sch.image_linked",
                format!("linked image {name} not imported: the file a document names is not read"),
                detail,
            );
            continue;
        }
        let Some(picture) = &image.picture else {
            let why = image.picture_note.as_deref().unwrap_or("it has no picture");
            report.warn_detail(
                "sch.image_dropped",
                format!("image {name} not imported: {why}"),
                detail,
            );
            continue;
        };
        let bytes = match placeable(picture) {
            Ok(bytes) => bytes,
            Err(why) => {
                report.warn_detail(
                    "sch.image_dropped",
                    format!("image {name} not imported: {why}"),
                    detail,
                );
                continue;
            }
        };
        let facts = match check_image(&bytes) {
            Ok(facts) => facts,
            Err(why) => {
                report.warn_detail(
                    "sch.image_dropped",
                    format!("image {name} not imported: Signex does not place it: {why}"),
                    detail,
                );
                continue;
            }
        };
        if picture.from_preview {
            let why = image
                .picture_note
                .as_deref()
                .unwrap_or("its own bytes are not read");
            report.warn_detail(
                "sch.image_preview",
                format!(
                    "image {name} imported from its stored preview, at the preview's size: {why}"
                ),
                detail.clone(),
            );
        }
        if image.orientation % 4 != 0 || image.rotation != 0.0 {
            report.warn_detail(
                "sch.image_rotation_dropped",
                format!("image {name} placed unturned: a Signex image does not turn"),
                serde_json::json!({
                    "file": name,
                    "orientation": image.orientation,
                    "rotation": image.rotation,
                }),
            );
        }
        let path = format!(
            "{IMAGE_ASSET_DIR}/{}-{}.{}",
            file_stem(&name),
            &facts.hash[..12],
            facts.format.extension()
        );
        if !assets.iter().any(|a| a.path == path) {
            assets.push(ImageAsset {
                path: path.clone(),
                bytes,
            });
        }
        let (top_left, size) = placed(image, frame);
        let mut placed = SchImage::new(Uuid::new_v4(), top_left, size, path, facts.hash.clone());
        placed.source_px = Some([facts.width_px, facts.height_px]);
        placed.keep_aspect = image.keep_aspect;
        placed.border = image.border;
        sheet.drawings.push(SchDrawing::Image(placed));
    }
    assets
}

/// Bytes Signex places: the picture's own when it is PNG, JPEG, GIF or
/// SVG; a BMP (a preview) as a PNG.
fn placeable(p: &Picture) -> Result<Vec<u8>, String> {
    match p.kind {
        PictureKind::Png | PictureKind::Jpeg | PictureKind::Gif | PictureKind::Svg => {
            Ok(p.bytes.clone())
        }
        PictureKind::Bmp => bmp_to_png(&p.bytes),
        other => Err(format!(
            "its picture is {}, which Signex does not place",
            other.name()
        )),
    }
}

/// The image's box on the sheet: top-left corner and size, mm. The two
/// stored corners may come either way round.
fn placed(image: &SourceImage, frame: &Frame) -> (signex_types::schematic::Point, (f64, f64)) {
    let (a, b) = (image.location, image.corner);
    let lo = Pt::new(a.x.min(b.x), a.y.min(b.y));
    let hi = Pt::new(a.x.max(b.x), a.y.max(b.y));
    // Y up in the source: the top-left is the low x and the high y.
    let top_left = frame.world(Pt::new(lo.x, hi.y));
    let bottom_right = frame.world(Pt::new(hi.x, lo.y));
    let size = (bottom_right.x - top_left.x, bottom_right.y - top_left.y);
    (top_left, size)
}

/// The file name a report shows: the stored path's last part.
fn shown_name(path: &str) -> String {
    let last = path.rsplit(['\\', '/']).next().unwrap_or(path).trim();
    if last.is_empty() {
        "(unnamed)".into()
    } else {
        last.to_string()
    }
}

/// A file-system-safe stem of `name`: letters, digits, `-` and `_`.
fn file_stem(name: &str) -> String {
    let stem = name.rsplit_once('.').map_or(name, |(s, _)| s);
    let safe: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(48)
        .collect();
    if safe.is_empty() {
        "image".into()
    } else {
        safe
    }
}

#[cfg(test)]
#[path = "images_tests.rs"]
mod tests;

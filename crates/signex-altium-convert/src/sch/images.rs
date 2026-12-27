//! Images on a sheet (#92): each image record on the sheet becomes a
//! Signex image and its picture a file under the project's
//! `assets/images/`, which the caller writes. The template's images are
//! its artwork, not imported (Signex draws its own title block); an image
//! inside a part is dropped and reported, as a Signex symbol holds none.
//! Reported too: a linked image (its file is not read), an image with no
//! usable picture, a stored preview used for the picture, and a turned
//! image (a Signex image never turns). Each stored picture is checked and
//! hashed once, however many records name it.

use std::collections::HashMap;

use altium_format::sch::{Pt, SchDoc};
use altium_format::sch_image::{ImageOwner, Picture, PictureKind, SchImage as SourceImage};
use altium_format::sch_image_png::bmp_to_png;
use signex_types::image_asset::{IMAGE_ASSET_DIR, ImageFacts, asset_file_name, check_image};
use signex_types::schematic::{SchDrawing, SchImage, SchematicSheet};
use uuid::Uuid;

use super::Frame;
use crate::report::Report;

/// The longest file-name stem an asset keeps, before its hash.
const MAX_STEM: usize = 48;

/// An image file the sheet refers to, for the caller to write under the
/// project root at `path`.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageAsset {
    pub path: String,
    pub bytes: Vec<u8>,
}

/// The asset paths given out so far, with the hash of each: one per
/// project, so two different pictures never share a path.
#[derive(Debug, Default)]
pub struct ImageNames {
    hashes: HashMap<String, String>,
}

impl ImageNames {
    /// The path of the picture `facts` from a source file `name`: its safe
    /// name and the start of its hash, or the whole hash where another
    /// picture has that path already.
    fn path(&mut self, name: &str, facts: &ImageFacts) -> String {
        let file = asset_file_name(name, facts.format);
        let (stem, ext) = file.rsplit_once('.').unwrap_or((&file, ""));
        let stem: String = stem.chars().take(MAX_STEM).collect();
        let short = format!("{IMAGE_ASSET_DIR}/{stem}-{}.{ext}", &facts.hash[..12]);
        let path = match self.hashes.get(&short) {
            Some(h) if *h != facts.hash => {
                format!("{IMAGE_ASSET_DIR}/{stem}-{}.{ext}", facts.hash)
            }
            _ => short,
        };
        self.hashes.insert(path.clone(), facts.hash.clone());
        path
    }
}

/// A stored picture made placeable, once per row.
struct Ready {
    path: String,
    hash: String,
    px: [u32; 2],
    /// Why the stored preview stands in, when it does.
    preview_why: Option<String>,
}

/// Place each sheet image of `doc` on `sheet`; the files to write come
/// back. With `place` false (a caller that writes no image files), an
/// image that would be placed is reported as not imported by its source
/// name instead, and nothing is read, placed or said about placing it.
pub(crate) fn add_images(
    doc: &SchDoc,
    frame: &Frame,
    sheet: &mut SchematicSheet,
    names: &mut ImageNames,
    place: bool,
    report: &mut Report,
) -> Vec<ImageAsset> {
    let mut assets: Vec<ImageAsset> = Vec::new();
    let mut rows: HashMap<usize, Result<Ready, String>> = HashMap::new();
    for image in &doc.images {
        let name = shown_name(&image.file_name);
        let detail = serde_json::json!({ "file": name });
        let dropped = |why: &str, report: &mut Report| {
            report.warn_detail(
                "sch.image_dropped",
                format!("image {name} not imported: {why}"),
                detail.clone(),
            );
        };
        match image.owner {
            ImageOwner::Template => continue,
            ImageOwner::Component(slot) => {
                let part = (doc.components.get(slot))
                    .and_then(|c| c.designator.as_ref())
                    .map(|d| d.text.trim())
                    .filter(|d| !d.is_empty())
                    .unwrap_or("(unnamed)");
                let why = format!("inside part {part}'s symbol; a Signex symbol holds no images");
                dropped(&why, report);
                continue;
            }
            ImageOwner::Sheet => {}
        }
        if !image.embedded {
            report.warn_detail(
                "sch.image_linked",
                format!("linked image {name} not imported: the file a document names is not read"),
                detail.clone(),
            );
            continue;
        }
        let Some(picture) = &image.picture else {
            dropped(
                image.picture_note.as_deref().unwrap_or("it has no picture"),
                report,
            );
            continue;
        };
        if !place {
            dropped("image files are not written by this caller", report);
            continue;
        }
        let ready = rows.entry(picture.row).or_insert_with(|| {
            let (bytes, facts, preview_why) = placeable(picture)?;
            let path = names.path(&name, &facts);
            assets.push(ImageAsset {
                path: path.clone(),
                bytes,
            });
            Ok(Ready {
                path,
                hash: facts.hash,
                px: [facts.width_px, facts.height_px],
                preview_why,
            })
        });
        let ready = match ready {
            Ok(ready) => ready,
            Err(why) => {
                dropped(why, report);
                continue;
            }
        };
        if let Some(why) = &ready.preview_why {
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
        // Signex's border is one line of its own (None / Line): a width
        // or colour the source sets is not kept.
        if image.border && (image.border_width != 0 || image.border_color != 0) {
            report.warn_detail(
                "sch.image_border_style",
                format!("image {name}'s border drawn as Signex's line: its width and colour are not kept"),
                serde_json::json!({
                    "file": name,
                    "width": image.border_width,
                    "color": image.border_color,
                }),
            );
        }
        let (top_left, size) = placed(image, frame);
        let path = ready.path.clone();
        let mut placed = SchImage::new(Uuid::new_v4(), top_left, size, path, ready.hash.clone());
        placed.source_px = Some(ready.px);
        placed.keep_aspect = image.keep_aspect;
        placed.border = image.border;
        sheet.drawings.push(SchDrawing::Image(placed));
    }
    assets
}

/// The bytes Signex places for `p`, their facts, and why the stored
/// preview stands in when it does: the native image when it reads, else
/// the preview as a PNG.
fn placeable(p: &Picture) -> Result<(Vec<u8>, ImageFacts, Option<String>), String> {
    let native = match p.native() {
        Some((kind, bytes)) => match ready_bytes(kind, bytes) {
            Ok((bytes, facts)) => return Ok((bytes, facts, None)),
            Err(why) => format!("its {} bytes do not read: {why}", kind.name()),
        },
        None => p
            .note
            .clone()
            .unwrap_or_else(|| "its own bytes are not read".into()),
    };
    let Some(preview) = p.preview() else {
        return Err(native);
    };
    match ready_bytes(PictureKind::Bmp, preview) {
        Ok((bytes, facts)) => Ok((bytes, facts, Some(native))),
        Err(why) => Err(format!(
            "{native}; its stored preview does not read either: {why}"
        )),
    }
}

/// `bytes` of `kind` as a file Signex places (a BMP as a PNG), checked.
fn ready_bytes(kind: PictureKind, bytes: &[u8]) -> Result<(Vec<u8>, ImageFacts), String> {
    let bytes = match kind {
        PictureKind::Png | PictureKind::Jpeg | PictureKind::Gif | PictureKind::Svg => {
            bytes.to_vec()
        }
        PictureKind::Bmp => bmp_to_png(bytes)?,
        other => return Err(format!("Signex does not place {}", other.name())),
    };
    let facts = check_image(&bytes).map_err(|e| e.to_string())?;
    Ok((bytes, facts))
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

#[cfg(test)]
#[path = "images_tests.rs"]
mod tests;

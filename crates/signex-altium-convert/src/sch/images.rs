//! Images (#92, #108): each image record on a sheet becomes a Signex image,
//! one inside a placed part a picture of the part's symbol, and their
//! pictures files under the project's `assets/images/`, which the caller
//! writes. The template's images are its artwork, not imported (Signex
//! draws its own title block). Reported too: a linked image (its file is
//! not read), an image with no usable picture, a stored preview used for
//! the picture, a turn Signex does not keep and a border's look. Each
//! stored picture is checked and hashed once, however many records name
//! it.

use std::collections::HashMap;

use altium_format::sch::{Pt, SchDoc};
use altium_format::sch_image::{ImageOwner, Picture, PictureKind, SchImage as SourceImage};
use altium_format::sch_image_png::bmp_to_png;
use signex_library::symbol_picture_path;
use signex_types::image_asset::{IMAGE_ASSET_DIR, ImageFacts, asset_file_name, check_image};
use signex_types::schematic::{Graphic, LibGraphic, Point, SchDrawing, SchImage, SchematicSheet};
use uuid::Uuid;

use super::{Frame, Placement};
use crate::report::Report;
use crate::units::mm;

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
struct Prepared {
    bytes: Vec<u8>,
    facts: ImageFacts,
    /// Why the stored preview stands in, when it does.
    preview_why: Option<String>,
    /// The path a sheet image of it has, once one is placed.
    sheet_path: Option<String>,
}

/// Where a picture's file goes: by the source name for a sheet image, by
/// its content for a symbol's, as a Signex library and project name it.
#[derive(Clone, Copy)]
pub(crate) enum PathKind {
    Sheet,
    Symbol,
}

/// A picture ready to place.
pub(crate) struct Ready {
    pub(crate) path: String,
    pub(crate) hash: String,
    pub(crate) px: [u32; 2],
}

/// The pictures of one document's images, each stored one made placeable
/// once, and the files the placed images need. With `place` false (a
/// caller that writes no image files), an image that would be placed is
/// reported as not imported by its source name instead, and nothing is
/// read, placed or said about placing it.
pub(crate) struct Pictures<'n> {
    names: &'n mut ImageNames,
    place: bool,
    rows: HashMap<usize, Result<Prepared, String>>,
    assets: Vec<ImageAsset>,
}

impl<'n> Pictures<'n> {
    pub(crate) fn new(names: &'n mut ImageNames, place: bool) -> Self {
        Self {
            names,
            place,
            rows: HashMap::new(),
            assets: Vec::new(),
        }
    }

    /// Start the next source document: its pictures are numbered by row
    /// from 0 again, so the prepared rows of the last one are forgotten.
    /// The files and their names are kept (#141).
    pub(crate) fn next_document(&mut self) {
        self.rows.clear();
    }

    pub(crate) fn into_assets(self) -> Vec<ImageAsset> {
        self.assets
    }

    /// The picture of `image`, its file kept, or `None` with the reason
    /// said. `detail` names it in each report; `turn`, when set, is said
    /// after its preview and before its border.
    pub(crate) fn ready(
        &mut self,
        image: &SourceImage,
        at: PathKind,
        detail: &serde_json::Value,
        turn: Option<(String, serde_json::Value)>,
        report: &mut Report,
    ) -> Option<Ready> {
        let name = shown_name(&image.file_name);
        let dropped = |why: &str, report: &mut Report| {
            report.warn_detail(
                "sch.image_dropped",
                format!("image {name} not imported: {why}"),
                detail.clone(),
            );
        };
        if !image.embedded {
            report.warn_detail(
                "sch.image_linked",
                format!("linked image {name} not imported: the file a document names is not read"),
                detail.clone(),
            );
            return None;
        }
        let Some(picture) = &image.picture else {
            dropped(
                image.picture_note.as_deref().unwrap_or("it has no picture"),
                report,
            );
            return None;
        };
        if !self.place {
            dropped("image files are not written by this caller", report);
            return None;
        }
        let prepared = self.rows.entry(picture.row).or_insert_with(|| {
            let (bytes, facts, preview_why) = placeable(picture)?;
            Ok(Prepared {
                bytes,
                facts,
                preview_why,
                sheet_path: None,
            })
        });
        let prepared = match prepared {
            Ok(prepared) => prepared,
            Err(why) => {
                dropped(why, report);
                return None;
            }
        };
        if let Some(why) = &prepared.preview_why {
            report.warn_detail(
                "sch.image_preview",
                format!(
                    "image {name} imported from its stored preview, at the preview's size: {why}"
                ),
                detail.clone(),
            );
        }
        if let Some((message, turn)) = turn {
            report.warn_detail("sch.image_rotation_dropped", message, turn);
        }
        // Signex's border is one line of its own (None / Line): a width
        // or colour the source sets is not kept.
        if image.border && (image.border_width != 0 || image.border_color != 0) {
            let mut look = detail.clone();
            look["width"] = image.border_width.into();
            look["color"] = image.border_color.into();
            report.warn_detail(
                "sch.image_border_style",
                format!("image {name}'s border drawn as Signex's line: its width and colour are not kept"),
                look,
            );
        }
        let facts = &prepared.facts;
        let path = match at {
            PathKind::Sheet => {
                let names = &mut *self.names;
                (prepared.sheet_path)
                    .get_or_insert_with(|| names.path(&name, facts))
                    .clone()
            }
            PathKind::Symbol => symbol_picture_path(&facts.hash, facts.format),
        };
        if !self.assets.iter().any(|a| a.path == path) {
            self.assets.push(ImageAsset {
                path: path.clone(),
                bytes: prepared.bytes.clone(),
            });
        }
        Some(Ready {
            path,
            hash: facts.hash.clone(),
            px: [facts.width_px, facts.height_px],
        })
    }
}

/// Place each sheet image of `doc` on `sheet`, its file kept in
/// `pictures`. Images inside parts are their symbols' ([`part_pictures`]).
pub(crate) fn place_sheet_images(
    doc: &SchDoc,
    frame: &Frame,
    sheet: &mut SchematicSheet,
    pictures: &mut Pictures,
    report: &mut Report,
) {
    for image in doc.images.iter().filter(|i| i.owner == ImageOwner::Sheet) {
        let name = shown_name(&image.file_name);
        let detail = serde_json::json!({ "file": name });
        let turn = (image.orientation % 4 != 0 || image.rotation != 0.0).then(|| {
            (
                format!("image {name} placed unturned: a Signex image does not turn"),
                serde_json::json!({
                    "file": name,
                    "orientation": image.orientation,
                    "rotation": image.rotation,
                }),
            )
        });
        let Some(ready) = pictures.ready(image, PathKind::Sheet, &detail, turn, report) else {
            continue;
        };
        let (top_left, size) = placed(image, frame);
        let mut placed = SchImage::new(Uuid::new_v4(), top_left, size, ready.path, ready.hash);
        placed.source_px = Some(ready.px);
        placed.keep_aspect = image.keep_aspect;
        placed.border = image.border;
        sheet.drawings.push(SchDrawing::Image(placed));
    }
}

/// The pictures of the part at `slot` of `doc`, as graphics of its symbol
/// in library space (#108): its images drawn in the part's body style,
/// each in its unit. Each turns and flips with the part, as Signex draws a
/// symbol's pictures; a turn of its own is reported.
pub(super) fn part_pictures(
    doc: &SchDoc,
    slot: usize,
    place: &Placement,
    part: &str,
    pictures: &mut Pictures,
    report: &mut Report,
) -> Vec<LibGraphic> {
    let Some(comp) = doc.components.get(slot) else {
        return Vec::new();
    };
    let mine = (doc.images.iter()).filter(|i| i.owner == ImageOwner::Component(slot));
    let mut out = Vec::new();
    for image in mine.filter(|i| i.display_mode == comp.display_mode) {
        let name = shown_name(&image.file_name);
        let detail = serde_json::json!({ "file": name, "part": part });
        let own = place.local_turns(u8::try_from(image.orientation.rem_euclid(4)).unwrap_or(0));
        let turn = (own != 0 || image.rotation != 0.0).then(|| {
            (
                format!(
                    "image {name} in part {part} turns with the part only: its own turn is not kept"
                ),
                serde_json::json!({
                    "file": name,
                    "part": part,
                    "orientation": image.orientation,
                    "rotation": image.rotation,
                }),
            )
        });
        let Some(ready) = pictures.ready(image, PathKind::Symbol, &detail, turn, report) else {
            continue;
        };
        let corners = (place.local(image.location), place.local(image.corner));
        let unit = u32::try_from(image.part)
            .ok()
            .filter(|&p| p > 0)
            .unwrap_or(0);
        out.push(LibGraphic {
            unit,
            body_style: 1,
            graphic: Graphic::Image(symbol_picture(image, corners, (unit, 1), ready)),
            authored_fill: None,
        });
    }
    out
}

/// A symbol's picture of `image` whose box has the corners `a` and `b` in
/// library space (mils, y up): the box's corner with the smallest x and y,
/// its width along +x and its height along +y, as a Signex symbol holds it.
/// Its id comes from its content, box, unit and body style, so two parts
/// with the same body share one symbol, and one picture in two units or
/// bodies of a symbol is two pictures.
pub(crate) fn symbol_picture(
    image: &SourceImage,
    (a, b): (Pt, Pt),
    (unit, body_style): (u32, u8),
    ready: Ready,
) -> SchImage {
    let lo = Point::new(mm(a.x.min(b.x)), mm(a.y.min(b.y)));
    let size = (mm((a.x - b.x).abs()), mm((a.y - b.y).abs()));
    let key = format!(
        "{}|{}|{}|{}|{}|{unit}|{body_style}",
        ready.hash, lo.x, lo.y, size.0, size.1
    );
    let uuid = Uuid::new_v5(&Uuid::NAMESPACE_OID, key.as_bytes());
    let mut picture = SchImage::new(uuid, lo, size, ready.path, ready.hash);
    picture.source_px = Some(ready.px);
    picture.keep_aspect = image.keep_aspect;
    picture.border = image.border;
    picture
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
fn placed(image: &SourceImage, frame: &Frame) -> (Point, (f64, f64)) {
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
pub(crate) fn shown_name(path: &str) -> String {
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

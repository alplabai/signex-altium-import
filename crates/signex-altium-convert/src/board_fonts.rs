//! The font files a board embeds, carried into the project's fonts folder
//! (#168) so board strings find their face there. Every record that gives
//! a whole TrueType or OpenType file is copied, commercial faces included
//! (maintainer decision of 2026-12-31), except a font that forbids
//! embedding, which is reported by family; each file is named by the hash of
//! its bytes as the project font list requires, so two different files
//! never share a name and the same file is written once. Mapping:
//! `docs/CONVERSION.md`, "Embedded fonts".

use std::collections::BTreeSet;
use std::sync::Arc;

use altium_format::pcb::PcbDoc;
use altium_format::pcb_embedded_fonts::{
    EmbeddedFont, FontInflateProblem, FontPayload, MAX_FONT_PAYLOAD_BYTES, inflate_font,
    inflate_font_prefix,
};
use serde_json::{Value, json};
use signex_types::image_asset::content_hash;
use signex_types::project::{
    FontEmbedding, FontFace, MAX_PROJECT_FONT_BYTES, MAX_PROJECT_FONT_FILES,
    MAX_PROJECT_FONT_TOTAL_BYTES, ProjectData, project_font_asset_path,
};

use crate::report::Report;

/// A font file for the caller to write under the project root at `path`.
#[derive(Debug, Clone, PartialEq)]
pub struct FontAsset {
    /// `assets/fonts/<sha256>.<ext>`.
    pub path: String,
    /// Shared, so each board's strings read the file without a copy (#180).
    pub bytes: Arc<Vec<u8>>,
    /// The family and style of each record that gave these bytes.
    pub faces: Vec<FontFace>,
    pub embedding: FontEmbedding,
}

/// The font files of a project's boards, each once.
#[derive(Debug, Default)]
pub struct ProjectFonts {
    files: Vec<FontAsset>,
    total_bytes: u64,
    /// One entry per family, style and file copied, in board order.
    copied: Vec<Value>,
}

impl ProjectFonts {
    /// The files to write, in the order first met.
    pub fn files(&self) -> &[FontAsset] {
        &self.files
    }

    /// The families the files are listed under, trimmed and lower case,
    /// as board strings match them.
    pub fn carried_families(&self) -> BTreeSet<String> {
        (self.files.iter())
            .flat_map(|file| &file.faces)
            .map(|face| face.family.trim().to_lowercase())
            .collect()
    }

    /// Take the fonts board `doc` (written as `document`) embeds; a record
    /// that gives no font file is reported and skipped.
    pub fn add_board(&mut self, doc: &PcbDoc, document: &str, report: &mut Report) {
        let fonts = &doc.embedded_fonts;
        for font in &fonts.fonts {
            if let Err(why) = self.add(font) {
                report_skipped(font, document, why, report);
            }
        }
        report_unread(fonts, document, report);
    }

    fn add(&mut self, font: &EmbeddedFont) -> Result<(), &'static str> {
        let family = match font.family.trim() {
            "" => font.full_name.trim(),
            family => family,
        };
        if family.is_empty() {
            return Err("no_family");
        }
        let FontPayload::Stored(payload) = &font.payload else {
            return Err("payload_over_cap");
        };
        // Refused before anything is inflated: a full project, then a file
        // whose first bytes are no sfnt magic (a board may hold 256 records).
        let left = MAX_PROJECT_FONT_TOTAL_BYTES.saturating_sub(self.total_bytes);
        if self.files.len() >= MAX_PROJECT_FONT_FILES || left == 0 {
            return Err("project_limit");
        }
        let head = inflate_font_prefix(payload, 4).map_err(inflate_why)?;
        sfnt_extension(&head).ok_or("not_a_font")?;
        // A file already copied costs nothing, so the cap also lets in one
        // the size of the largest file copied: its bytes may be that file's.
        let largest = (self.files.iter())
            .map(|file| file.bytes.len() as u64)
            .max()
            .unwrap_or(0);
        let cap = MAX_PROJECT_FONT_BYTES.min(left.max(largest));
        let bytes = inflate_font(payload, usize::try_from(cap).unwrap_or(usize::MAX)).map_err(
            |problem| match problem {
                FontInflateProblem::TooLarge if cap < MAX_PROJECT_FONT_BYTES => "project_limit",
                problem => inflate_why(problem),
            },
        )?;
        let (extension, embedding) = sfnt_facts(&bytes).ok_or("not_a_font")?;
        let embedding = embedding.ok_or("permission_unread")?;
        if !embedding.allows_project_copy() {
            return Err("restricted");
        }
        let face = FontFace {
            family: family.to_string(),
            style: font.style.trim().to_string(),
        };
        let path = project_font_asset_path(&content_hash(&bytes), extension);
        let at = match self.files.iter().position(|file| file.path == path) {
            Some(at) => at,
            None => {
                let size = bytes.len() as u64;
                let too_many = self.files.len() >= MAX_PROJECT_FONT_FILES;
                if too_many || self.total_bytes + size > MAX_PROJECT_FONT_TOTAL_BYTES {
                    return Err("project_limit");
                }
                self.total_bytes += size;
                self.files.push(FontAsset {
                    path: path.clone(),
                    bytes: Arc::new(bytes),
                    faces: Vec::new(),
                    embedding,
                });
                self.files.len() - 1
            }
        };
        let file = &mut self.files[at];
        if !file.faces.contains(&face) {
            file.faces.push(face.clone());
            self.copied.push(json!({
                "family": face.family,
                "style": face.style,
                "file": path,
                "full_name": font.full_name,
            }));
        }
        Ok(())
    }

    /// List every file in the project's font list. A file the list refuses
    /// is reported and dropped: it is not written, not named as copied and
    /// its families are not carried. Call it before [`Self::files`] and
    /// [`Self::carried_families`] are read.
    pub fn list_in(&mut self, data: &mut ProjectData, report: &mut Report) {
        let mut refused = Vec::new();
        for file in &self.files {
            if let Err(problem) =
                data.add_project_font_file(&file.path, &file.faces, file.embedding)
            {
                report.warn_detail(
                    "pcb.embedded_font_skipped",
                    format!(
                        "embedded font file {} not copied: the project's font list refuses \
                         it ({problem})",
                        file.path
                    ),
                    json!({ "file": file.path, "why": "not_listed" }),
                );
                refused.push(file.path.clone());
            }
        }
        if refused.is_empty() {
            return;
        }
        self.files.retain(|file| !refused.contains(&file.path));
        self.copied
            .retain(|c| !refused.iter().any(|path| c["file"] == path.as_str()));
        self.total_bytes = self.files.iter().map(|file| file.bytes.len() as u64).sum();
    }

    /// The one line naming each font copied: family, style and file.
    pub fn report(&self, report: &mut Report) {
        if self.copied.is_empty() {
            return;
        }
        let names: Vec<String> = (self.copied.iter())
            .map(|c| {
                let style = c["style"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("no style");
                format!(
                    "{} {style} ({})",
                    c["family"].as_str().unwrap_or_default(),
                    c["file"].as_str().unwrap_or_default()
                )
            })
            .collect();
        report.warn_detail(
            "pcb.embedded_fonts",
            format!(
                "{} font(s) the boards embed copied into the project's fonts: {}",
                self.copied.len(),
                names.join(", ")
            ),
            json!({ "fonts": self.copied }),
        );
    }
}

/// For board `doc` imported alone, `document`: one line saying its
/// embedded fonts are not copied, as there is no project to put them in.
/// None for a board that embeds none.
pub fn report_without_project(doc: &PcbDoc, document: &str, report: &mut Report) {
    let fonts = &doc.embedded_fonts.fonts;
    if fonts.is_empty() {
        return;
    }
    let families: BTreeSet<&str> = fonts.iter().map(display_family).collect();
    let families: Vec<&str> = families.into_iter().collect();
    report.warn_detail(
        "pcb.embedded_fonts_no_project",
        format!(
            "{document} embeds {} font(s) ({}), not copied: a board imported alone has no \
             project to put them in; import its project to carry them",
            fonts.len(),
            families.join(", ")
        ),
        json!({ "document": document, "fonts": fonts.len(), "families": families }),
    );
}

/// The extension a project stores the file under and its embedding
/// permission, when `bytes` reads as one TrueType or OpenType font: an sfnt
/// magic, a whole table directory and a `head` table inside the file. A
/// collection is not one font. A font with no `OS/2` table states no
/// restriction; the permission is `None` when its `OS/2` does not read or
/// its flags are a set no version defines.
pub fn sfnt_facts(bytes: &[u8]) -> Option<(&'static str, Option<FontEmbedding>)> {
    let extension = sfnt_extension(bytes)?;
    let face = ttf_parser::RawFace::parse(bytes, 0).ok()?;
    face.table(ttf_parser::Tag::from_bytes(b"head"))?;
    let embedding = match face.table(ttf_parser::Tag::from_bytes(b"OS/2")) {
        None => Some(FontEmbedding::Installable),
        Some(table) => (ttf_parser::os2::Table::parse(table))
            .and_then(|t| t.permissions())
            .map(|permission| match permission {
                ttf_parser::Permissions::Installable => FontEmbedding::Installable,
                ttf_parser::Permissions::Editable => FontEmbedding::Editable,
                ttf_parser::Permissions::PreviewAndPrint => FontEmbedding::PreviewAndPrint,
                ttf_parser::Permissions::Restricted => FontEmbedding::Restricted,
            }),
    };
    Some((extension, embedding))
}

/// The extension of a single TrueType or OpenType file by its sfnt magic,
/// the first four bytes; a collection or anything else gives none.
fn sfnt_extension(bytes: &[u8]) -> Option<&'static str> {
    match bytes.get(..4)? {
        [0, 1, 0, 0] | b"true" => Some("ttf"),
        b"OTTO" => Some("otf"),
        _ => None,
    }
}

fn inflate_why(problem: FontInflateProblem) -> &'static str {
    match problem {
        FontInflateProblem::NotZlib(_) => "not_zlib",
        FontInflateProblem::CutShort => "payload_cut_short",
        FontInflateProblem::TooLarge => "file_over_cap",
    }
}

const MIB: u64 = 1024 * 1024;

fn report_skipped(font: &EmbeddedFont, document: &str, why: &'static str, report: &mut Report) {
    let reason = match why {
        "no_family" => "it names no family".to_string(),
        "payload_over_cap" => format!(
            "its payload is over {} MiB",
            MAX_FONT_PAYLOAD_BYTES as u64 / MIB
        ),
        "not_zlib" => "its payload is not a whole zlib stream".to_string(),
        "payload_cut_short" => "its payload ends before the zlib end of stream".to_string(),
        "file_over_cap" => format!(
            "the file is over the {} MiB a project font may be",
            MAX_PROJECT_FONT_BYTES / MIB
        ),
        "not_a_font" => "the file does not read as a TrueType or OpenType font".to_string(),
        "restricted" | "permission_unread" => {
            let what = if why == "restricted" {
                "forbids embedding"
            } else {
                "has an embedding permission that does not read, taken as forbidding it"
            };
            return report.warn_detail(
                "pcb.embedded_font_skipped",
                format!(
                    "embedded font family {} (record {} of {document}) {what}, so it is not \
                     copied into the project; install the font yourself to draw its strings",
                    display_family(font),
                    font.index
                ),
                skipped_detail(font, document, why),
            );
        }
        _ => format!(
            "copying it would pass the {MAX_PROJECT_FONT_FILES} font files or {} MiB of \
             fonts a project may hold",
            MAX_PROJECT_FONT_TOTAL_BYTES / MIB
        ),
    };
    report.warn_detail(
        "pcb.embedded_font_skipped",
        format!(
            "embedded font {} (record {} of {document}) not copied: {reason}",
            display_name(font),
            font.index
        ),
        skipped_detail(font, document, why),
    );
}

fn skipped_detail(font: &EmbeddedFont, document: &str, why: &str) -> Value {
    json!({
        "document": document,
        "record": font.index,
        "full_name": font.full_name,
        "family": font.family,
        "style": font.style,
        "why": why,
    })
}

/// The family a record names, else its full name.
fn display_family(font: &EmbeddedFont) -> &str {
    [&font.family, &font.full_name]
        .into_iter()
        .map(|n| n.trim())
        .find(|n| !n.is_empty())
        .unwrap_or("with no name")
}

fn display_name(font: &EmbeddedFont) -> &str {
    [&font.full_name, &font.family]
        .into_iter()
        .map(|n| n.trim())
        .find(|n| !n.is_empty())
        .unwrap_or("with no name")
}

/// One line when the storage did not read to its end.
fn report_unread(
    fonts: &altium_format::pcb_embedded_fonts::EmbeddedFonts,
    document: &str,
    report: &mut Report,
) {
    let mut parts = Vec::new();
    if let Some(e) = &fonts.error {
        parts.push(format!("the storage does not read ({e})"));
    }
    if let Some(cut) = &fonts.cut_short {
        parts.push(format!(
            "record {} at byte {} and every one after it are not read: {}",
            cut.index, cut.offset, cut.what
        ));
    }
    let counted = fonts.header_count.and_then(|n| usize::try_from(n).ok());
    if fonts.cut_short.is_none() && counted.is_some_and(|n| n > fonts.fonts.len()) {
        parts.push(format!(
            "the header counts {} records, the data holds {}",
            counted.unwrap_or_default(),
            fonts.fonts.len()
        ));
    }
    if fonts.past_count > 0 {
        parts.push(format!(
            "{} bytes after the header's {} records are not read",
            fonts.past_count,
            fonts.header_count.unwrap_or_default()
        ));
    }
    if parts.is_empty() {
        return;
    }
    report.warn_detail(
        "pcb.embedded_fonts_unread",
        format!("embedded fonts of {document}: {}", parts.join("; ")),
        json!({
            "document": document,
            "error": fonts.error,
            "cut_at_record": fonts.cut_short.as_ref().map(|c| c.index),
            "past_count_bytes": fonts.past_count,
        }),
    );
}

#[cfg(test)]
#[path = "board_fonts_tests.rs"]
mod tests;

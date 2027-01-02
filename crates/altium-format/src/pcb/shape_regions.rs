//! A board's shape-based regions (`ShapeBasedRegions6/Data`, #193): the
//! solid pieces of its pours' saved fill, with arcs on their outlines.
//! They are read and kept on the document, not imported. Layout:
//! `docs/FORMAT_NOTES.md`, "Shape-based regions".
//!
//! Twin records: a solid pour piece is usually saved twice, once here
//! (`ISSHAPEBASED=TRUE`, corners that may be arcs) and once in
//! `Regions6/Data` (`ISSHAPEBASED=FALSE`, straight segments). A record of
//! this stream counts only when it says TRUE, a `Regions6` record only
//! when it says FALSE, and a `Regions6` record saying TRUE is left out
//! when the board has shape-based records. A pair is matched by the
//! primitive GUID table, else by the same layer and identity with
//! contours equal within 100 nm. One of each pair is drawn, never both
//! (inferred, not proven). The converter applies the rule to a pour's
//! stored fill; this module only reads.

use super::records::{region_head, region_holes};
use super::{Common, coord, pt};
use crate::bin::Reader;
use crate::error::Result;
use crate::params::Params;
use crate::sch::Pt;

/// The stream's name, for read errors.
const STREAM: &str = "ShapeBasedRegions6";

/// The bytes of one outline corner: u8 arc flag, i32 x, y, centre x,
/// centre y, radius, f64 start and end angle.
const CORNER_BYTES: usize = 37;

/// The primitive type of a region record.
const REGION_TYPE: u8 = 11;

/// One outline corner of a shape-based region, as stored; lengths in mils.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ShapeCorner {
    /// The first byte is not 0: the segment is an arc.
    pub is_arc: bool,
    pub at: Pt,
    pub center: Pt,
    pub radius: f64,
    /// Degrees, as stored.
    pub start: f64,
    /// Degrees, as stored.
    pub end: f64,
}

/// A shape-based region record.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ShapeRegion {
    pub common: Common,
    /// `KIND=`, 0 when it states none.
    pub kind: i64,
    /// The corners as stored: the stored count plus one, the last closing
    /// the ring.
    pub outline: Vec<ShapeCorner>,
    /// An arc corner's start or end angle is not a finite number: the
    /// corner is kept as stored, but the outline is not known. (Points,
    /// centres and radii are integers, always finite.)
    pub outline_unread: bool,
    /// The holes as stored, straight segments in the file's frame; empty
    /// when `holes_unread`.
    pub holes: Vec<Vec<Pt>>,
    /// A hole ran past the record or had a corner that is no number.
    pub holes_unread: bool,
    pub params: Params,
    /// Bytes after the last hole, of unknown meaning, not read; 0 when
    /// `holes_unread`, as where the holes end is not known.
    pub trailing_bytes: usize,
}

impl ShapeRegion {
    /// `ISSHAPEBASED` as stored; `None` when the record states none.
    pub fn stated_shape_based(&self) -> Option<bool> {
        stated_shape_based(&self.params)
    }

    /// `SUBPOLYINDEX` as stored: the sub-polygon number within its pour,
    /// -1 off a pour; its exact meaning is not known.
    pub fn sub_polygon_index(&self) -> Option<i64> {
        self.params.i64("SUBPOLYINDEX")
    }
}

/// `ISSHAPEBASED` in `p`; `None` when it is not there.
pub(super) fn stated_shape_based(p: &Params) -> Option<bool> {
    p.get("ISSHAPEBASED").map(|_| p.bool("ISSHAPEBASED"))
}

/// The board's shape-based regions.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ShapeRegions {
    pub regions: Vec<ShapeRegion>,
    /// A record did not read; the ones before it are kept.
    pub unread: bool,
    pub error: Option<String>,
    /// Records of another type, counted, not read, and data after a type 0
    /// (which ends the stream), counted as one.
    pub skipped: usize,
}

/// The regions of the `ShapeBasedRegions6/Data` stream `read`: none
/// without one.
pub fn shape_regions_read(read: Result<Option<Vec<u8>>>) -> ShapeRegions {
    let mut out = ShapeRegions::default();
    let fault = match read {
        Ok(Some(data)) => records(&data, &mut out).err(),
        Ok(None) => None,
        Err(e) => Some(e),
    };
    if let Some(e) = fault {
        out.unread = true;
        out.error = Some(e.to_string());
    }
    out
}

fn records(data: &[u8], out: &mut ShapeRegions) -> Result<()> {
    let mut r = Reader::new(data, STREAM);
    while !r.is_empty() {
        match r.u8("primitive type")? {
            // A 0 ends the stream; data after it counts as one skipped
            // record, so the caller can tell.
            0 => {
                out.skipped += usize::from(!r.is_empty());
                break;
            }
            REGION_TYPE => out
                .regions
                .push(shape_region(r.block("shape-based region")?)?),
            _ => {
                r.block("skipped primitive")?;
                out.skipped += 1;
            }
        }
    }
    Ok(())
}

/// One record, `b` its content after the type byte and length.
fn shape_region(b: &[u8]) -> Result<ShapeRegion> {
    let mut r = Reader::new(b, STREAM);
    let (common, hole_count, params) = region_head(b, &mut r)?;
    let stored = r.u32("shape-based region corner count")? as usize;
    let count = stored.saturating_add(1);
    let mut outline = Vec::with_capacity(count.min(r.remaining() / CORNER_BYTES));
    for _ in 0..count {
        outline.push(corner(&mut r)?);
    }
    let outline_unread = outline.iter().any(|c| c.is_arc && !angles_finite(c));
    let read = region_holes(&mut r, hole_count);
    let trailing_bytes = if read.is_some() { r.remaining() } else { 0 };
    Ok(ShapeRegion {
        common,
        kind: params.i64("KIND").unwrap_or(0),
        outline,
        outline_unread,
        holes_unread: read.is_none(),
        holes: read.unwrap_or_default(),
        params,
        trailing_bytes,
    })
}

fn angles_finite(c: &ShapeCorner) -> bool {
    c.start.is_finite() && c.end.is_finite()
}

fn corner(r: &mut Reader) -> Result<ShapeCorner> {
    Ok(ShapeCorner {
        is_arc: r.u8("shape-based corner arc")? != 0,
        at: pt(r, "shape-based corner")?,
        center: pt(r, "shape-based corner centre")?,
        radius: coord(r, "shape-based corner radius")?,
        start: r.f64("shape-based corner start")?,
        end: r.f64("shape-based corner end")?,
    })
}

#[cfg(test)]
#[path = "shape_regions_tests.rs"]
mod tests;

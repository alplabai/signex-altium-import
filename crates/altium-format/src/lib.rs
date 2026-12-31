//! Clean-room reader for Altium Designer's binary design files.
//!
//! Layering, bottom up:
//!
//! - [`container`] — the OLE2 compound-file wrapper every binary file uses.
//! - [`params`] / [`bin`] / [`sch_stream`] — record framing and decoding.
//! - [`sch`] — `.SchDoc` / `.SchLib` into a typed record model.
//! - [`pcb`] — `.PcbDoc` / `.PcbLib` into a typed primitive model;
//!   [`pcb_rules`] a board's design rules.
//! - [`prj`] — `.PrjPcb` project files (INI text).
//! - [`harness_file`] — `.Harness` harness definitions (text).
//!
//! Nothing here knows about Signex; the conversion lives in
//! `signex-altium-convert`. Format notes and provenance: `docs/FORMAT_NOTES.md`.

pub mod bin;
pub mod container;
pub mod error;
pub mod harness_file;
pub mod intlib;
pub mod limits;
pub mod params;
pub mod pcb;
pub mod pcb_classes;
pub mod pcb_diff_pairs;
pub mod pcb_dimensions;
pub mod pcb_embedded_fonts;
pub mod pcb_mask_shapes;
mod pcb_pad_corners;
pub mod pcb_primitive_masks;
pub mod pcb_rules;
pub mod prj;
pub mod sch;
pub mod sch_directives;
pub mod sch_harness;
pub mod sch_image;
pub mod sch_image_png;
mod sch_setup;
mod sch_shape;
pub mod sch_stream;

pub use container::Container;
pub use error::{Error, Result};
pub use params::Params;

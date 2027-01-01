//! Map the `altium-format` model onto Signex native types.
//!
//! - [`sch`]: `SchDoc` -> `SchematicSheet` (symbols become embedded
//!   `lib_symbols`, one per distinct Altium library reference).
//! - [`harness`]: signal harnesses of the sheets and the project's harness
//!   definitions.
//! - [`pcb`]: `PcbDoc` -> `PcbBoard`.
//! - [`Report`]: what was approximated or dropped, so the CLI can say so.
//!
//! Conventions this crate bridges are written up in
//! `docs/CONVERSION.md`.

mod area_geom;
mod board_areas;
mod board_bottom_mask;
mod board_drawn;
pub mod board_fonts;
mod board_hole_mask;
mod board_length_groups;
mod board_mask;
mod board_paste;
mod board_regions;
mod board_scoped_rules;
mod board_tenting;
pub mod check;
pub mod codes;
mod component_names;
mod contacts;
pub mod dblib;
mod footprint_areas;
mod geom;
pub mod harness;
mod keepouts;
pub mod library;
pub mod libset;
mod multilayer;
mod octagon;
mod outline_loops;
mod overline;
mod own_keepout_pads;
mod pad_arc;
pub mod pad_joins;
mod pad_layer_sizes;
mod pad_layer_table;
mod pad_lines;
mod pad_openings;
pub mod part_links;
mod part_texts;
mod part_value;
mod paste_percent;
pub mod paths;
pub mod pcb;
mod pin_numbers;
mod port_end;
mod refs;
pub mod report;
mod rule_scope;
pub mod sch;
mod sheet_text;
pub mod source_ids;
mod text;
mod units;
mod wire_joins;

pub use overline::report_project_joins;
pub use report::Report;

/// The `generator` written into converted documents: a neutral id that
/// names no source tool.
pub const GENERATOR: &str = "signex-import";

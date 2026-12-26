//! The catalogue of report codes. Each code is `<area>.<what>` and never
//! changes meaning; `docs/CONVERSION.md` ("Report codes") lists them with
//! the same severities.

use crate::report::Severity::{self, Approximated as A, Dropped as D, Error as E, Info as I};

/// Every code with its severity.
pub const CODES: &[(&str, Severity)] = &[
    // Library symbols.
    ("symbol.pin_ieee_unmapped", D),
    ("symbol.bezier_polygon", A),
    ("symbol.rounded_rect_radius", A),
    ("symbol.unreadable", E),
    ("symbol.record_dropped", D),
    ("part.symbol_unreadable", E),
    ("symbol.display_mode_dropped", D),
    ("symbol.pin_decoration_merged", A),
    ("symbol.text_sanitized", A),
    ("symbol.reference_unresolved", A),
    ("symbol.pin_numbers_split", A),
    ("symbol.pin_number_duplicate", A),
    ("symbol.comment_value_unset", I),
    ("footprint.text_sanitized", A),
    // Schematic sheets.
    ("sch.rounded_rect_square", A),
    ("sch.bezier_polygon", A),
    ("sch.image_dropped", D),
    ("sch.record_dropped", D),
    ("sch.note_not_carried", A),
    ("sch.directive_not_carried", A),
    ("sch.directive_rule_dropped", D),
    ("sch.directive_child_dropped", D),
    ("sch.directive_text_dropped", D),
    ("sch.diff_pair_merged", A),
    ("sch.diff_pair_class_mismatch", A),
    ("sch.diff_pair_unmerged", A),
    ("sch.note_tabs", A),
    ("sch.blanket_bounding_box", A),
    ("sch.blanket_style_not_carried", A),
    ("sch.blanket_no_outline", D),
    ("sch.blanket_class_inferred", A),
    ("sch.junction_added", I),
    ("sch.reference_unresolved", A),
    ("sch.port_end_unmatched", A),
    ("sch.harness_label_stub", I),
    ("sch.harness_label_on_wire", A),
    ("sch.pin_numbers_split", A),
    ("sch.overline_names_joined", A),
    ("sch.overline_kept", A),
    ("sch.pin_number_duplicate", A),
    ("sch.comment_value_unset", I),
    ("sch.value_from_comment", A),
    ("sch.unit_value_replaced", A),
    ("sch.parameter_not_drawn", A),
    ("sch.additional_unreadable", D),
    ("sch.harness_type_missing", A),
    ("sch.harness_connector_split", A),
    ("sch.harness_port_type_dropped", D),
    ("sch.harness_not_carried", D),
    ("sch.harness_bus_dropped", D),
    ("sch.harness_entry_side", D),
    ("sch.harness_entry_crossing", D),
    ("sch.harness_line_over_entry", D),
    ("sch.harness_entry_renamed", A),
    ("sch.harness_name_changed", A),
    ("sch.harness_port_labels", A),
    ("sch.harness_label_crossing", A),
    ("sch.harness_port_unjoined", D),
    ("sch.harness_too_deep", D),
    // Library footprints.
    ("footprint.courtyard_text_dropped", D),
    ("footprint.graphic_layer_unmapped", D),
    ("footprint.region_pad_shape", A),
    ("footprint.region_not_drawn", I),
    ("footprint.cavity_dropped", D),
    ("footprint.keepout_line_dropped", D),
    ("footprint.region_pad_copper", A),
    ("footprint.region_pads_joined", A),
    ("footprint.cutout", I),
    ("footprint.keepout_flag_unexpected", A),
    ("footprint.not_written", E),
    ("footprint.via_dropped", D),
    ("footprint.courtyard_segments_dropped", D),
    ("footprint.courtyard_open_bbox", A),
    ("footprint.pad_octagon_custom", A),
    ("footprint.pad_paste_margin_board_rule", A),
    ("footprint.pad_mask_margin_board_rule", A),
    ("footprint.pad_mask_bottom_unheld", A),
    ("footprint.pad_mask_from_hole", A),
    ("footprint.pad_mask_from_hole_lost", D),
    ("footprint.pad_mask_bottom_lost", D),
    ("footprint.pad_paste_removed", A),
    ("footprint.pad_mask_removed", A),
    ("footprint.unplated_corners_dropped", D),
    ("footprint.slotted_drill", I),
    // Boards.
    ("pcb.keepout_line_no_width", D),
    ("pcb.keepout_non_copper", D),
    ("pcb.footprint_keepout_moved", A),
    ("pcb.keepout_restrictions_merged", A),
    ("pcb.keepout_flag_unexpected", A),
    ("pcb.keepout_mask_unread", A),
    // Ids from the source's own ids; `pcb.component_uid_dropped` before.
    ("pcb.source_id_fallback", I),
    ("sch.source_id_fallback", I),
    ("pcb.free_pad_holder", A),
    ("pcb.plane_split_line_dropped", D),
    ("pcb.copper_arc_flattened", A),
    ("pcb.plane_void_keepout", A),
    ("pcb.pour_hatch_solid", A),
    ("pcb.pour_island_area_unread", A),
    ("pcb.pour_island_area_measure", A),
    ("pcb.pour_neck_removal_lost", A),
    ("pcb.region_too_few_points", D),
    ("pcb.footprint_region_split", I),
    ("pcb.footprint_region_dropped", D),
    ("pcb.region_cutout_dropped", D),
    ("pcb.footprint_cutout", I),
    ("pcb.footprint_pour_cutout_board", A),
    ("pcb.region_not_drawn", I),
    ("pcb.overline_names_joined", A),
    ("pcb.body_dropped", D),
    ("pcb.primitive_dropped", D),
    ("pcb.plane_no_outline", D),
    ("pcb.split_plane_nets_lost", D),
    ("pcb.plane_no_net", A),
    ("pcb.pullback_not_applied", A),
    ("pcb.pullback_corner_beveled", A),
    ("pcb.layer_unmapped", A),
    // Mechanical layers past 16, boards and libraries (#80).
    ("layer.mechanical_beyond", A),
    ("footprint.mechanical_beyond", D),
    ("layer.mechanical_undefined", I),
    ("layer.kind_conflict", A),
    ("layer.id_unknown", A),
    ("layer.id_disagrees", A),
    ("pcb.copper_layer_unheld", A),
    // The layer stack (#86).
    ("pcb.stack_read", I),
    ("pcb.stack_note", A),
    ("pcb.stack_refused", A),
    ("pcb.via_span_provisional", A),
    ("pcb.via_span_ambiguous", A),
    ("pcb.plane_not_poured", D),
    // Mechanical layer pairs (#84).
    ("layer.mechanical_pairs_not_carried", I),
    ("layer.mechanical_pair_unread", I),
    ("pcb.pad_octagon_custom", A),
    ("pcb.pad_octagon_rect", A),
    ("pcb.pad_octagon_opening", A),
    ("pcb.pad_octagon_layer_shape", A),
    ("pcb.pad_layer_size_dropped", D),
    ("pcb.pad_shape_arc", D),
    ("footprint.pad_shape_arc", D),
    ("pcb.pad_layer_block_unread", D),
    ("pcb.pad_paste_removed", A),
    ("pcb.pad_mask_removed", A),
    ("pcb.pad_mode_unknown", A),
    ("pcb.pad_netlist_mask_open", A),
    ("pcb.pad_tenting_lost", D),
    ("pcb.opening_region_link_mismatch", A),
    ("pcb.pad_paste_drawn", A),
    ("pcb.pad_mask_drawn_unread", A),
    ("pcb.pad_mask_shape_no_region", A),
    ("pcb.pad_mask_shape_open", D),
    ("pcb.pad_mask_drawn", A),
    ("pcb.pad_mask_drawn_open", D),
    ("pcb.opening_region_no_pad", D),
    ("pcb.mask_shapes_unread", A),
    ("pcb.pad_mask_bottom_unheld", A),
    ("pcb.pad_mask_from_hole", A),
    ("pcb.pad_mask_from_hole_lost", D),
    ("pcb.pad_mask_bottom_lost", D),
    ("pcb.mask_rule_bottom_unheld", A),
    ("pcb.rule_tenting_unused", A),
    ("pcb.mask_rule_tenting_unread", A),
    ("pcb.paste_rule_unused", A),
    ("pcb.paste_rule_field_unread", A),
    ("pcb.paste_percent_not_carried", A),
    ("pcb.paste_rule_cache_differs", A),
    ("pcb.paste_percent_unsized", A),
    ("pcb.rule_cache_used", A),
    ("pcb.rule_cache_missing", A),
    ("pcb.rule_cache_differs", A),
    ("pcb.mask_rule_scoped", D),
    ("pcb.mask_rule_narrower", I),
    ("pcb.rule_scope_chosen", I),
    ("pcb.rule_scope_skipped", A),
    ("pcb.classes_unread", A),
    ("pcb.class_unnamed", A),
    ("pcb.mask_rule_none", A),
    ("pcb.mask_rule_tenting", D),
    ("pcb.mask_rule_unread", D),
    ("pcb.rules_unread", D),
    ("pcb.region_pad_shape", A),
    ("pcb.region_pad_not_shaped", D),
    ("pcb.free_region_pad_not_shaped", A),
    ("pcb.footprint_region_zone", A),
    ("pcb.footprint_fill_zone", A),
    ("pcb.opening_fill_outline", D),
    ("pcb.board_fill_outline", D),
    ("pcb.multilayer_fill_dropped", D),
    ("pcb.multilayer_item_dropped", D),
    // Projects.
    ("project.several_boards", I),
    ("project.harness_definition_merged", A),
    ("project.harness_line_unread", D),
    ("project.harness_file_unreadable", D),
    // Parts of a library run.
    ("part.pn_collision", A),
    ("part.footprint_missing", E),
    ("part.footprint_not_written", E),
    ("part.footprint_vias_dropped", A),
    ("part.pin_map_unread", E),
    ("part.footprint_no_current", I),
    ("part.model_skipped", I),
    ("part.param_ambiguous", I),
    ("part.param_dropped", D),
    ("part.text_sanitized", I),
    ("part.reference_unresolved", A),
    ("part.ansi_pipe_assumed", I),
    ("part.template_incomplete", I),
    ("part.row_invalid", E),
    ("footprint.name_collision", A),
    // 3D models.
    ("model.body_without_model", I),
    ("model.skipped", I),
    ("model.extra_body", E),
    ("model.missing", E),
    ("model.external", E),
    ("model.unreadable", E),
    ("model.not_step", E),
    ("model.placement_approximated", A),
    // Library runs (`signex-altium-import library`).
    ("table.disabled", I),
    ("table.missing", E),
    ("table.column_repeated", E),
    ("table.no_key", E),
    ("table.sim_skipped", I),
    ("table.reserved_unknown", I),
    ("table.lossy_text", I),
    ("library.search_truncated", I),
    ("library.difat_repaired", I),
    ("library.storage_skipped", I),
    ("row.key_missing", E),
    ("row.symbol_missing", E),
    ("row.symbol_library_missing", E),
    ("row.symbol_library_unreadable", E),
    ("row.footprint_library_unreadable", E),
    ("row.footprint_missing", E),
    ("row.footprint_library_missing", E),
    ("library.input_unreadable", E),
    ("library.crossref_mismatch", I),
    ("library.kept_referenced", I),
    ("library.kept_edited", I),
    ("library.kept_refused", E),
];

/// The severity of a catalogued code. An uncatalogued code is a bug in the
/// caller; it reads as `approximated` in release builds.
pub fn severity(code: &str) -> Severity {
    match CODES.iter().find(|(c, _)| *c == code) {
        Some((_, s)) => *s,
        None => {
            debug_assert!(false, "report code {code} is not in the catalogue");
            A
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_unique_and_well_formed() {
        for (i, (c, _)) in CODES.iter().enumerate() {
            assert!(c.contains('.'), "{c}");
            assert!(
                c.bytes().all(|b| b.is_ascii_lowercase()
                    || b.is_ascii_digit()
                    || b == b'_'
                    || b == b'.'),
                "{c}"
            );
            assert!(CODES[..i].iter().all(|(o, _)| o != c), "duplicate {c}");
        }
    }

    /// #56: the "no value yet" Comment is no loss.
    #[test]
    fn an_unset_comment_value_is_info() {
        for code in ["symbol.comment_value_unset", "sch.comment_value_unset"] {
            assert_eq!(severity(code), Severity::Info, "{code}");
        }
    }
}

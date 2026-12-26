//! The board's physical stack (#86): the source's stack rows as Signex's
//! [`LayerStack`], and the report of how the stack was read.

use altium_format::pcb::{BoardStack, StackRow, StackRowKind};
use signex_types::pcb_stack::{LayerStack, StackLayer, StackLayerKind};

use crate::report::Report;
use crate::units::mm;

/// Copper thickness of one ounce per square foot, mm.
const MM_PER_OZ: f64 = 0.0348;

/// Why the rows give no stack Signex can hold: `None` when they hold no
/// thickness at all (nothing to say), else the reason, for the report.
pub(super) type NoStack = Option<String>;

/// The stack Signex holds for `stack`, whose copper rows must be the
/// board's copper layers `layers` with tokens `copper` (top to bottom):
/// copper and dielectric thickness, dielectric constant and material, and
/// the solder mask rows the source gives. Overlay and paste rows carry no
/// thickness and are written as Signex's defaults. Taken only when every
/// gap between two copper rows has a dielectric with a height above 0, so
/// a missing or unread height can not make the board too thin.
pub(super) fn stackup(
    stack: &BoardStack,
    layers_in: &[altium_format::pcb::Layer],
    copper: &[String],
) -> Result<LayerStack, NoStack> {
    let rows = &stack.rows;
    let has_values = rows
        .iter()
        .any(|r| r.copper_mils.is_some() || r.dielectric.is_some());
    if !has_values {
        return Err(None);
    }
    let own: Vec<_> = rows.iter().filter_map(|r| r.layer).collect();
    if own != layers_in || own.len() != copper.len() {
        return Err(Some(
            "the stack rows' copper is not the board's copper layers; the stack's thickness is not used".into(),
        ));
    }
    if let Some(gap) = gap_without_height(rows) {
        return Err(Some(format!(
            "no dielectric height is read between {gap}; the stack's thickness is not used and the board keeps the default thickness"
        )));
    }
    let mut tokens = copper.iter();
    let mut layers = vec![
        StackLayer::new(StackLayerKind::Overlay),
        StackLayer::new(StackLayerKind::Paste),
    ];
    let masks = rows.iter().filter(|r| r.kind == StackRowKind::Mask).count();
    if masks == 0 {
        layers.push(StackLayer::new(StackLayerKind::SolderMask));
    }
    for r in rows {
        let Some(row) = stack_layer(r, &mut tokens) else {
            continue;
        };
        layers.push(row);
    }
    if masks == 0 {
        layers.push(StackLayer::new(StackLayerKind::SolderMask));
    }
    layers.extend([
        StackLayer::new(StackLayerKind::Paste),
        StackLayer::new(StackLayerKind::Overlay),
    ]);
    let out = LayerStack {
        name: None,
        layers,
        finish: None,
        via_types: Vec::new(),
    };
    if !out.layers.iter().all(StackLayer::numbers_valid) {
        return Err(Some(
            "a stack row's number is not a length or constant; the stack's thickness is not used"
                .into(),
        ));
    }
    Ok(out)
}

/// The first two copper rows with no dielectric of a height above 0
/// between them, named; `None` when every gap has one.
fn gap_without_height(rows: &[StackRow]) -> Option<String> {
    let mut last_copper: Option<&StackRow> = None;
    let mut filled = false;
    for r in rows {
        if r.layer.is_some() {
            if let Some(prev) = last_copper.filter(|_| !filled) {
                return Some(format!("{} and {}", prev.name, r.name));
            }
            last_copper = Some(r);
            filled = false;
        } else if r.kind == StackRowKind::Dielectric
            && r.dielectric.as_ref().is_some_and(|d| d.height_mils > 0.0)
        {
            filled = true;
        }
    }
    None
}

/// One source row as a Signex stack row; `None` for a surface row with no
/// thickness (overlay, paste), which the stack writes as its defaults.
fn stack_layer<'a>(
    r: &StackRow,
    tokens: &mut impl Iterator<Item = &'a String>,
) -> Option<StackLayer> {
    let kind = match r.kind {
        StackRowKind::Signal => StackLayerKind::Signal,
        StackRowKind::Plane => StackLayerKind::Plane,
        StackRowKind::Dielectric => StackLayerKind::Dielectric,
        StackRowKind::Mask => StackLayerKind::SolderMask,
        StackRowKind::Surface => return None,
    };
    let mut row = StackLayer::new(kind);
    row.name = r.name.clone();
    if kind.is_copper() {
        row.layer = tokens.next().cloned().unwrap_or_default();
        if let Some(mils) = r.copper_mils {
            row.thickness_mm = mm(mils);
            row.copper_weight_oz = mm(mils) / MM_PER_OZ;
        }
    }
    if let Some(d) = &r.dielectric {
        row.thickness_mm = mm(d.height_mils);
        if d.constant > 0.0 {
            row.dielectric_constant = d.constant;
        }
        if !d.material.trim().is_empty() {
            row.material = d.material.trim().to_string();
        }
    }
    Some(row)
}

/// Report how the stack was read: the family and copper count (info),
/// each note the reader made, and a refused stack.
pub(super) fn report_stack(stack: &BoardStack, report: &mut Report) {
    let copper = stack.rows.iter().filter(|r| r.layer.is_some()).count();
    match stack.family {
        Some(family) => report.warn_detail(
            "pcb.stack_read",
            format!(
                "layer stack read from the {} rows: {copper} copper layer(s)",
                family.as_str()
            ),
            serde_json::json!({ "family": family.as_str(), "copper": copper }),
        ),
        None => report.warn(
            "pcb.stack_read",
            "the board header holds no layer stack rows",
        ),
    }
    for note in &stack.notes {
        report.warn("pcb.stack_note", note.clone());
    }
    if let Some(why) = &stack.refused {
        report.warn_detail(
            "pcb.stack_refused",
            format!(
                "{why}; a two-layer board is assumed, and copper on other layers is on Unmapped layers"
            ),
            serde_json::json!({}),
        );
    }
}

#[cfg(test)]
#[path = "stackup_tests.rs"]
mod tests;

//! The layer names of [`super`]: Altium layers to `.snxpcb` layer tokens.

use std::collections::BTreeMap;

use altium_format::pcb::{
    MechPairs, MechRow, Primitives, is_known_saved_id, layer_id_disagrees, mechanical_rows,
};
use signex_types::format::parse_pcb_layer;
use signex_types::pcb_layer::{MechanicalLayer, PcbLayer};

use super::*;

/// The token prefix of a mechanical layer past what Signex holds (#80).
pub(crate) const UNHELD_PREFIX: &str = "UnmappedMechanical";

/// Altium layer -> the layer name `.snxpcb` files use.
pub(crate) struct LayerNames {
    /// The header's mechanical layers by number (#80): names, enabled
    /// flags and kind texts, 1..16 and past 16 alike.
    mech: BTreeMap<u16, MechRow>,
    kinds: HashMap<Layer, LayerKind>,
    /// Mechanical layers whose kind the kind table and the header's kind
    /// text name differently (the table is taken), for the report.
    kind_conflicts: Vec<u16>,
    /// A board's copper layers by Altium id: top, the inner layers in stack
    /// order (mid and plane layers alike) and bottom. Empty for a library.
    copper: HashMap<u32, String>,
    /// The copper stack top to bottom: token and whether it is a plane.
    pub(crate) stack: Vec<(String, bool)>,
    /// The source layer of each [`LayerNames::stack`] entry, in the same
    /// order (#161: a pad's per-layer size goes by its mid layer number).
    pub(crate) stack_layers: Vec<Layer>,
    /// The internal planes in the stack: plane number and token.
    pub(crate) planes: Vec<(u16, String)>,
    /// Source layers with no Signex layer that items used, for the report.
    unmapped: RefCell<BTreeSet<u32>>,
    /// Mechanical layers past what Signex holds that items used (#80).
    beyond: RefCell<BTreeSet<u16>>,
    /// Mechanical layers past 16 that items used and the header does not
    /// define or enable (#80).
    undefined: RefCell<BTreeSet<u16>>,
    /// Mid 31 and up and Plane 17 and up that items used (#82).
    copper_unheld: RefCell<BTreeSet<Layer>>,
}

/// The token of a mid layer or plane past what the byte names (#82):
/// `UnmappedMid<m>` / `UnmappedPlane<m>`.
fn copper_past_byte(l: Layer) -> Option<String> {
    (l.mid_past_byte().map(|m| format!("UnmappedMid{m}")))
        .or_else(|| l.plane_past_byte().map(|m| format!("UnmappedPlane{m}")))
}

impl LayerNames {
    /// A board's names: its copper stack numbered top to bottom as Signex
    /// numbers it (`TopCopper`, `Inner1Copper`, .., `BottomCopper`), planes
    /// in their stack place. A stack Signex cannot hold is refused.
    pub(super) fn for_doc(doc: &PcbDoc) -> Result<Self, ConvertError> {
        let mut names = Self::from_params(&doc.board.params, &doc.layer_kinds);
        let mut stack: Vec<Layer> = doc.board.copper_stack.iter().map(|(l, _)| *l).collect();
        if stack.is_empty() {
            stack = vec![Layer::TOP, Layer::BOTTOM];
        }
        if stack.len() > MAX_COPPER_LAYERS {
            return Err(ConvertError::TooManyCopperLayers {
                count: stack.len(),
                max: MAX_COPPER_LAYERS,
            });
        }
        let last = stack.len() - 1;
        for (i, layer) in stack.iter().enumerate() {
            let token = match i {
                0 => "TopCopper".to_string(),
                i if i == last => "BottomCopper".to_string(),
                i => format!("Inner{i}Copper"),
            };
            names.copper.insert(layer.0, token.clone());
            if let Some(n) = layer.plane_number() {
                names.planes.push((n, token.clone()));
            }
            names.stack.push((token, layer.is_plane()));
            names.stack_layers.push(*layer);
        }
        Ok(names)
    }

    /// The board's copper tokens, top to bottom.
    pub(crate) fn copper_tokens(&self) -> Vec<String> {
        self.stack.iter().map(|(token, _)| token.clone()).collect()
    }

    /// The board's signal layers (copper that is not a plane), top to
    /// bottom; empty for a library.
    pub(crate) fn signal_layers(&self) -> Vec<Layer> {
        (self.stack_layers.iter().copied())
            .filter(|l| !l.is_plane())
            .collect()
    }

    /// From a header carrying the mechanical layer rows (`Board6`, or a
    /// PcbLib's `Library/Data`) and the file's layer-kind table. A row's
    /// kind text fills in a layer the table leaves out; where both name a
    /// kind and differ, the table's is taken and the layer is reported.
    pub(crate) fn from_params(
        params: &altium_format::Params,
        kinds: &HashMap<Layer, LayerKind>,
    ) -> Self {
        let mech = mechanical_rows(params);
        let mut kinds = kinds.clone();
        let mut kind_conflicts = Vec::new();
        for (&n, row) in &mech {
            let Some(text) = row.kind.as_deref().and_then(LayerKind::from_text) else {
                continue;
            };
            match kinds.get(&Layer::mechanical_n(n)) {
                None => {
                    kinds.insert(Layer::mechanical_n(n), text);
                }
                Some(table) if *table != text => kind_conflicts.push(n),
                Some(_) => {}
            }
        }
        Self {
            mech,
            kinds,
            kind_conflicts,
            copper: HashMap::new(),
            stack: Vec::new(),
            stack_layers: Vec::new(),
            planes: Vec::new(),
            unmapped: RefCell::new(BTreeSet::new()),
            beyond: RefCell::new(BTreeSet::new()),
            undefined: RefCell::new(BTreeSet::new()),
            copper_unheld: RefCell::new(BTreeSet::new()),
        }
    }

    /// A mechanical layer's own name in the header: not empty and not its
    /// default `Mechanical N`.
    fn own_name(&self, n: u16) -> Option<&str> {
        self.mech
            .get(&n)
            .map(|row| row.name.trim())
            .filter(|name| !name.eq_ignore_ascii_case(&format!("Mechanical {n}")))
            .filter(|name| !name.is_empty())
    }

    /// The board's mechanical layers as layer table rows (signex #3133), so
    /// Signex counts them as the board's (lists them, and names none as
    /// missing when a footprint is placed): every `MechanicalN` an item of
    /// `board` is on, and every mechanical layer the source names other
    /// than its default `Mechanical N` that stays a mechanical layer here
    /// (Mechanical 17 and up included, #80), lowest first, numbered on from
    /// the copper rows. Its display name is the source's name, when the
    /// source gave it one of its own. As in a native board, a non-copper
    /// row has no `layer_type`.
    pub(crate) fn mechanical_rows(&self, board: &PcbBoard) -> Vec<LayerDef> {
        let mut used: BTreeSet<u16> = BTreeSet::new();
        let fp_layers = board
            .footprints
            .iter()
            .flat_map(|fp| fp.graphics.iter().map(|g| g.layer.as_str()));
        let layers = (board.graphics.iter().map(|g| g.layer.as_str()))
            .chain(board.texts.iter().map(|t| t.layer.as_str()))
            .chain(board.free.arcs.iter().map(|a| a.layer.as_str()))
            .chain(board.free.dimensions.iter().map(|d| d.layer.as_str()))
            .chain(fp_layers);
        for token in layers {
            if let Some(PcbLayer::Mechanical(m)) = parse_pcb_layer(token) {
                used.insert(u16::from(m.index()));
            }
        }
        // A named layer this build reads as courtyard, fab or the outline
        // is one of the board's technical layers, which every board has.
        let named = (self.mech.keys().copied())
            .filter(|&n| n <= u16::from(MechanicalLayer::MAX))
            .filter(|&n| self.own_name(n).is_some())
            .filter(|&n| self.mechanical(n) == format!("Mechanical{n}"));
        used.extend(named);
        let first = board.layers.iter().map(|l| u16::from(l.id) + 1).max();
        let first = first.unwrap_or(0);
        used.into_iter()
            .zip(first..)
            .filter_map(|(n, id)| {
                Some(LayerDef {
                    id: u8::try_from(id).ok()?,
                    name: format!("Mechanical{n}"),
                    layer_type: String::new(),
                    display_name: self.own_name(n).unwrap_or_default().to_string(),
                })
            })
            .collect()
    }

    /// One report line per source layer that had no Signex layer, then the
    /// mechanical-layer lines of [`Self::report_mechanical`].
    pub(crate) fn report_unmapped(&self, report: &mut Report) {
        for n in self.unmapped.borrow().iter() {
            report.warn_detail(
                "pcb.layer_unmapped",
                format!("source layer {n} has no Signex layer; its items are on Unmapped{n}"),
                serde_json::json!({ "layer": n }),
            );
        }
        for l in self.copper_unheld.borrow().iter() {
            let token = copper_past_byte(*l).unwrap_or_default();
            report.warn_detail(
                "pcb.copper_layer_unheld",
                format!(
                    "source {l} is in no copper stack this importer reads (the stack is read by layer byte, which ends at Mid 30 and Plane 16); its items are on {token}, not on another copper layer, and are left out of fabrication output, DRC and connectivity until the layer is assigned in Signex"
                ),
                serde_json::json!({ "layer": l.to_string() }),
            );
        }
        self.report_mechanical(false, report);
    }

    /// One report line per mechanical layer past what Signex holds or not
    /// defined by the header that items used, and per layer whose kinds
    /// disagree (#80). A board keeps items past Signex's layers on a layer
    /// of their own (`layer.mechanical_beyond`); a library drops its
    /// graphics there (`footprint.mechanical_beyond`).
    pub(crate) fn report_mechanical(&self, library: bool, report: &mut Report) {
        let max = MechanicalLayer::MAX;
        for n in self.beyond.borrow().iter() {
            let (code, what) = if library {
                (
                    "footprint.mechanical_beyond",
                    "footprint graphics there are dropped".to_string(),
                )
            } else {
                (
                    "layer.mechanical_beyond",
                    format!("its items are on {UNHELD_PREFIX}{n}"),
                )
            };
            report.warn_detail(
                code,
                format!(
                    "source Mechanical {n} has no Signex layer (Signex holds Mechanical 1 to {max}); {what}"
                ),
                serde_json::json!({ "mechanical": n }),
            );
        }
        for n in self.undefined.borrow().iter() {
            report.warn_detail(
                "layer.mechanical_undefined",
                format!(
                    "items on Mechanical {n}, which the source header does not define or enable"
                ),
                serde_json::json!({ "mechanical": n }),
            );
        }
        for n in &self.kind_conflicts {
            report.warn_detail(
                "layer.kind_conflict",
                format!(
                    "Mechanical {n}: the layer-kind table and the layer's kind text differ; the table's kind is used"
                ),
                serde_json::json!({ "mechanical": n }),
            );
        }
    }

    /// The token of `l` when it is one of the board's copper layers (in
    /// its stack); `None` otherwise.
    pub(crate) fn copper_of(&self, l: Layer) -> Option<&str> {
        self.copper.get(&l.0).map(String::as_str)
    }

    /// The token for `l`. Keepout items do not come here: they become
    /// keepout zones (`crate::keepouts`), so the keep-out layer itself,
    /// like any layer Signex has no name for, is reported as unmapped. On
    /// a board, a mid or plane layer outside the copper stack is unmapped
    /// too: its raw number could name a stack layer.
    pub(crate) fn of(&self, l: Layer) -> String {
        if let Some(token) = self.copper.get(&l.0) {
            return token.clone();
        }
        match l {
            Layer::TOP => "TopCopper".into(),
            Layer::BOTTOM => "BottomCopper".into(),
            Layer::TOP_OVERLAY => "TopSilkscreen".into(),
            Layer::BOTTOM_OVERLAY => "BottomSilkscreen".into(),
            Layer::TOP_SOLDER => "TopSolderMask".into(),
            Layer::BOTTOM_SOLDER => "BottomSolderMask".into(),
            Layer::TOP_PASTE => "TopPaste".into(),
            Layer::BOTTOM_PASTE => "BottomPaste".into(),
            Layer::MULTI_LAYER => "TopCopper".into(),
            Layer::DRILL_DRAWING => "DrillDrawing".into(),
            Layer::DRILL_GUIDE => "Notes".into(),
            _ => {
                if let Some(n) = l.mid().filter(|_| self.copper.is_empty()) {
                    // A library has no stack: the mid number is all there is.
                    format!("Inner{n}Copper")
                } else if let Some(n) = l.mechanical() {
                    self.mechanical_used(n)
                } else if let Some(token) = copper_past_byte(l) {
                    // No stack as read names it (#82): a layer of its own,
                    // never another copper layer.
                    self.copper_unheld.borrow_mut().insert(l);
                    token
                } else {
                    self.unmapped.borrow_mut().insert(l.0);
                    format!("Unmapped{}", l.0)
                }
            }
        }
    }

    /// The token of mechanical layer `n` an item is on (#80). Its role
    /// comes first: a layer the kind table or its name makes a courtyard,
    /// assembly or outline layer is that technical layer, whatever its
    /// number. Otherwise, past what Signex holds, it is kept on a layer of
    /// its own, `UnmappedMechanical<n>`, never moved onto another, and
    /// reported. Past 16 and not defined or enabled by the header it is
    /// reported too.
    fn mechanical_used(&self, n: u16) -> String {
        if n > 16 && !self.mech.get(&n).is_some_and(|row| row.enabled) {
            self.undefined.borrow_mut().insert(n);
        }
        let token = self.mechanical(n);
        if n > u16::from(MechanicalLayer::MAX) && token == format!("Mechanical{n}") {
            self.beyond.borrow_mut().insert(n);
            return format!("{UNHELD_PREFIX}{n}");
        }
        token
    }

    /// A mechanical layer's role: the kind table first, else its name.
    pub(crate) fn mechanical(&self, n: u16) -> String {
        match self.kinds.get(&Layer::mechanical_n(n)) {
            Some(LayerKind::CourtyardTop) => return "TopCourtyard".into(),
            Some(LayerKind::CourtyardBottom) => return "BottomCourtyard".into(),
            Some(LayerKind::AssemblyTop) => return "TopFab".into(),
            Some(LayerKind::AssemblyBottom) => return "BottomFab".into(),
            Some(LayerKind::BodyTop | LayerKind::BodyBottom) | None => {}
        }
        let name = self
            .mech
            .get(&n)
            .map(|row| row.name.to_ascii_lowercase())
            .unwrap_or_default();
        let bottom = name.contains("bottom");
        if name.contains("courtyard") {
            if bottom {
                "BottomCourtyard"
            } else {
                "TopCourtyard"
            }
            .into()
        } else if name.contains("assembly") {
            if bottom { "BottomFab" } else { "TopFab" }.into()
        } else if name.contains("outline") || name.contains("board shape") {
            "EdgeCuts".into()
        } else {
            format!("Mechanical{n}")
        }
    }
}

/// Report each side layer id of `primitives` outside the families the
/// format defines (`layer.id_unknown`), and each signal, plane or
/// mechanical id that names another layer than the item's byte
/// (`layer.id_disagrees`), once per id and layer with its count (#80,
/// #82); the legacy byte placed the item.
pub(crate) fn report_layer_ids(primitives: &Primitives, report: &mut Report) {
    let p = primitives;
    let commons = (p.tracks.iter().map(|x| &x.common))
        .chain(p.arcs.iter().map(|x| &x.common))
        .chain(p.fills.iter().map(|x| &x.common))
        .chain(p.texts.iter().map(|x| &x.common))
        .chain(p.pads.iter().map(|x| &x.common));
    let mut odd: BTreeMap<u32, usize> = BTreeMap::new();
    let mut other: BTreeMap<(u32, Layer), usize> = BTreeMap::new();
    for c in commons.filter(|c| c.layer_id != 0) {
        if !is_known_saved_id(c.layer_id) {
            *odd.entry(c.layer_id).or_default() += 1;
        } else if layer_id_disagrees(c) {
            *other.entry((c.layer_id, c.layer)).or_default() += 1;
        }
    }
    for ((id, layer), count) in other {
        let (on, named) = (layer.named(), Layer::of_saved_id(id).map(Layer::named));
        let named = named.unwrap_or_else(|| format!("{id:#010x}"));
        report.warn_detail(
            "layer.id_disagrees",
            format!("{count} item(s) on {on} name {named} in their layer id ({id:#010x}); the layer byte is used"),
            serde_json::json!({ "layer_id": id, "layer": on, "id_layer": named, "count": count }),
        );
    }
    for (id, count) in odd {
        report.warn_detail(
            "layer.id_unknown",
            format!("{count} item(s) name layer id {id:#010x}, which is no known layer family; their layer byte is used"),
            serde_json::json!({ "layer_id": id, "count": count }),
        );
    }
}

/// Report a library header's mechanical layer pairs (#84): a Signex board
/// holds layer pairs (signex #4331), a footprint library does not, so once
/// per library that it defines N pairs that are not carried, and each pair
/// that could not be read. `what` names it: "the library", or
/// "library <name>" in a library set. No pairs: no report. A board's pairs
/// are carried ([`super::mech_pairs::board_pairs`]).
pub(crate) fn report_pairs(pairs: &MechPairs, what: &str, report: &mut Report) {
    if !pairs.pairs.is_empty() {
        let n = pairs.pairs.len();
        let list: Vec<String> = (pairs.pairs.iter())
            .map(|(a, b)| format!("{a}-{b}"))
            .collect();
        report.warn_detail(
            "layer.mechanical_pairs_not_carried",
            format!(
                "{what} defines {n} mechanical layer pair(s) ({}); a Signex footprint library holds no layer pairs (a board does), so they are not carried",
                list.join(", ")
            ),
            serde_json::json!({ "pairs": pairs.pairs, "count": n, "of": what }),
        );
    }
    report_unread_pairs(pairs, what, report);
}

/// Each mechanical layer pair of `what` that could not be read.
pub(crate) fn report_unread_pairs(pairs: &MechPairs, what: &str, report: &mut Report) {
    for (k, why) in &pairs.unread {
        report.warn_detail(
            "layer.mechanical_pair_unread",
            format!("mechanical layer pair {k} of {what} not read: {why}"),
            serde_json::json!({ "pair": k, "of": what }),
        );
    }
}

#[cfg(test)]
#[path = "layer_rows_tests.rs"]
mod layer_rows_tests;

#[cfg(test)]
#[path = "mech_layer_tests.rs"]
mod mech_layer_tests;

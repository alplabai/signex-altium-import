//! The layer names of [`super`]: Altium layers to `.snxpcb` layer tokens.

use signex_types::format::parse_pcb_layer;
use signex_types::pcb_layer::PcbLayer;

use super::*;

/// Altium layer -> the layer name `.snxpcb` files use.
pub(crate) struct LayerNames {
    mech_names: HashMap<u8, String>,
    kinds: HashMap<u8, LayerKind>,
    /// A board's copper layers by Altium id: top, the inner layers in stack
    /// order (mid and plane layers alike) and bottom. Empty for a library.
    copper: HashMap<u8, String>,
    /// The copper stack top to bottom: token and whether it is a plane.
    pub(crate) stack: Vec<(String, bool)>,
    /// The internal planes in the stack: plane number and token.
    pub(crate) planes: Vec<(u8, String)>,
    /// Source layers with no Signex layer that items used, for the report.
    unmapped: RefCell<BTreeSet<u8>>,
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
            if let Some(n) = layer.plane() {
                names.planes.push((n, token.clone()));
            }
            names.stack.push((token, layer.plane().is_some()));
        }
        Ok(names)
    }

    /// The board's copper tokens, top to bottom.
    pub(crate) fn copper_tokens(&self) -> Vec<String> {
        self.stack.iter().map(|(token, _)| token.clone()).collect()
    }

    /// From a header carrying `LAYERnNAME` (`Board6`, or a PcbLib's
    /// `Library/Data`) and the file's layer-kind table.
    pub(crate) fn from_params(
        params: &altium_format::Params,
        kinds: &HashMap<u8, LayerKind>,
    ) -> Self {
        let mech_names = (1..=16u8)
            .filter_map(|n| {
                let name = params.string(&format!("LAYER{}NAME", n + 56));
                (!name.is_empty()).then_some((n, name))
            })
            .collect();
        Self {
            mech_names,
            kinds: kinds.clone(),
            copper: HashMap::new(),
            stack: Vec::new(),
            planes: Vec::new(),
            unmapped: RefCell::new(BTreeSet::new()),
        }
    }

    /// The board's mechanical layers as layer table rows (signex #3133), so
    /// Signex counts them as the board's (lists them, and names none as
    /// missing when a footprint is placed): every `MechanicalN` an item of
    /// `board` is on, and every mechanical layer the source names other
    /// than its default `Mechanical N` that stays a mechanical layer here,
    /// lowest first, numbered on from the copper rows. Its display name is
    /// the source's name, when the source gave it one of its own. As in a
    /// native board, a non-copper row has no `layer_type`.
    pub(crate) fn mechanical_rows(&self, board: &PcbBoard) -> Vec<LayerDef> {
        let mut used: BTreeSet<u8> = BTreeSet::new();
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
                used.insert(m.index());
            }
        }
        let own_name = |n: u8| {
            self.mech_names
                .get(&n)
                .map(|name| name.trim())
                .filter(|name| !name.eq_ignore_ascii_case(&format!("Mechanical {n}")))
                .filter(|name| !name.is_empty())
        };
        // A named layer this build reads as courtyard, fab or the outline
        // is one of the board's technical layers, which every board has.
        let named = (1..=16u8)
            .filter(|&n| own_name(n).is_some() && self.mechanical(n) == format!("Mechanical{n}"));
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
                    display_name: own_name(n).unwrap_or_default().to_string(),
                })
            })
            .collect()
    }

    /// One report line per source layer that had no Signex layer.
    pub(crate) fn report_unmapped(&self, report: &mut Report) {
        for n in self.unmapped.borrow().iter() {
            report.warn_detail(
                "pcb.layer_unmapped",
                format!("source layer {n} has no Signex layer; its items are on Unmapped{n}"),
                serde_json::json!({ "layer": n }),
            );
        }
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
                    self.mechanical(n)
                } else {
                    self.unmapped.borrow_mut().insert(l.0);
                    format!("Unmapped{}", l.0)
                }
            }
        }
    }

    /// A mechanical layer's role: the kind table first, else its name.
    fn mechanical(&self, n: u8) -> String {
        match self.kinds.get(&(n + 56)) {
            Some(LayerKind::CourtyardTop) => return "TopCourtyard".into(),
            Some(LayerKind::CourtyardBottom) => return "BottomCourtyard".into(),
            Some(LayerKind::AssemblyTop) => return "TopFab".into(),
            Some(LayerKind::AssemblyBottom) => return "BottomFab".into(),
            Some(LayerKind::BodyTop | LayerKind::BodyBottom) | None => {}
        }
        let name = self
            .mech_names
            .get(&n)
            .map(|s| s.to_ascii_lowercase())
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

#[cfg(test)]
#[path = "layer_rows_tests.rs"]
mod layer_rows_tests;

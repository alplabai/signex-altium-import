//! A board's custom mask shapes (`CustomMaskShapes/Data`, #45): per pad,
//! the paste and solder mask layers whose opening a shape of the pad's own
//! replaces. Layout and what is proven: `docs/FORMAT_NOTES.md`, "Custom
//! mask shapes".

use crate::error::Result;
use crate::params::Params;
use crate::pcb::{Layer, text_records};

/// A slot's shape as the file names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotShape {
    Round,
    Rectangle,
    Octagonal,
    RoundedRectangle,
    Custom,
}

impl SlotShape {
    fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_uppercase().as_str() {
            "ROUND" => Some(Self::Round),
            "RECTANGLE" => Some(Self::Rectangle),
            "OCTAGONAL" => Some(Self::Octagonal),
            "ROUNDEDRECTANGLE" => Some(Self::RoundedRectangle),
            "CUSTOM" => Some(Self::Custom),
            _ => None,
        }
    }
}

/// One slot: a shape that replaces the pad's opening on `layer`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MaskShapeSlot {
    /// A paste or solder mask layer.
    pub layer: Layer,
    pub shape: SlotShape,
    /// Sides in mils.
    pub width: f64,
    pub height: f64,
    /// Corner radius, percent (missing reads 50; 0..=100).
    pub corner_pct: u8,
    /// Offset from the pad in mils (missing reads 0).
    pub offset_x: f64,
    pub offset_y: f64,
}

/// The slots of one pad.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PadMaskShapes {
    /// The pad's place in the board's pad list, from 0.
    pub pad: usize,
    pub slots: Vec<MaskShapeSlot>,
}

/// A board's custom mask shapes, and how many records did not read
/// (each leaves its pad as it is).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MaskShapes {
    pub pads: Vec<PadMaskShapes>,
    pub unread: usize,
}

/// The layer a slot's `LAYER` names.
fn slot_layer(name: &str) -> Option<Layer> {
    match name.trim().to_ascii_uppercase().as_str() {
        "TOPPASTE" => Some(Layer::TOP_PASTE),
        "BOTTOMPASTE" => Some(Layer::BOTTOM_PASTE),
        "TOPSOLDER" => Some(Layer::TOP_SOLDER),
        "BOTTOMSOLDER" => Some(Layer::BOTTOM_SOLDER),
        _ => None,
    }
}

/// A length key in the file's unit (1/10000 mil), in mils; `default` when
/// absent, `None` when present but not a whole number.
fn length(p: &Params, key: &str, default: Option<f64>) -> Option<f64> {
    match p.get(key).map(str::trim) {
        None | Some("") => default,
        Some(raw) => raw.parse::<i64>().ok().map(|v| v as f64 / 10_000.0),
    }
}

/// The slots of one record, under `SPM<n>.` or, when no `SPM0.` key
/// exists, the old `S<n>.`; read while `LAYER` names one of the four mask
/// and paste layers. `None` when a slot's shape or size does not read.
fn slots(p: &Params) -> Option<Vec<MaskShapeSlot>> {
    let new_keys = p
        .iter()
        .any(|(k, _)| k.to_ascii_uppercase().starts_with("SPM0."));
    let prefix = if new_keys { "SPM" } else { "S" };
    let mut out = Vec::new();
    for n in 0.. {
        let key = |field: &str| format!("{prefix}{n}.{field}");
        let Some(layer) = slot_layer(p.str(&key("LAYER"))) else {
            break;
        };
        let shape = SlotShape::from_name(p.str(&key("SHAPE")))?;
        let width = length(p, &key("XSIZE"), None)?;
        let height = length(p, &key("YSIZE"), None)?;
        let corner_pct = match p.get(&key("CRPCT")).map(str::trim) {
            None | Some("") => 50,
            Some(raw) => raw.parse::<i64>().ok()?.clamp(0, 100) as u8,
        };
        out.push(MaskShapeSlot {
            layer,
            shape,
            width,
            height,
            corner_pct,
            offset_x: length(p, &key("XOFFSET"), Some(0.0))?,
            offset_y: length(p, &key("YOFFSET"), Some(0.0))?,
        });
    }
    Some(out)
}

/// One record: its pad (`PRIMITIVEINDEX`, from 0) and slots; `None` when
/// either does not read.
fn record(p: &Params) -> Option<PadMaskShapes> {
    let pad = usize::try_from(p.i64("PRIMITIVEINDEX")?).ok()?;
    Some(PadMaskShapes {
        pad,
        slots: slots(p)?,
    })
}

/// Read `CustomMaskShapes/Data` as the container gave it: no stream is no
/// shapes; a stream that does not read counts as one unread record.
pub fn mask_shapes_read(read: Result<Option<Vec<u8>>>) -> MaskShapes {
    let records = match read.and_then(|data| text_records(data.as_deref(), "CustomMaskShapes")) {
        Ok(records) => records,
        Err(_) => {
            return MaskShapes {
                pads: Vec::new(),
                unread: 1,
            };
        }
    };
    let mut out = MaskShapes::default();
    for p in &records {
        match record(p) {
            Some(pad) => out.pads.push(pad),
            None => out.unread += 1,
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record_bytes(text: &str) -> Vec<u8> {
        let body = [text.as_bytes(), &[0]].concat();
        let mut b = (body.len() as u32).to_le_bytes().to_vec();
        b.extend_from_slice(&body);
        b
    }

    fn read(texts: &[&str]) -> MaskShapes {
        let data: Vec<u8> = texts.iter().flat_map(|t| record_bytes(t)).collect();
        mask_shapes_read(Ok(Some(data)))
    }

    /// A record names its pad and its slots; missing corner and offsets
    /// take their defaults.
    #[test]
    fn a_record_reads_its_pad_and_slots() {
        let got = read(&[
            "|PRIMITIVEINDEX=3|SPM0.LAYER=TOPPASTE|SPM0.SHAPE=RECTANGLE|SPM0.XSIZE=200000\
             |SPM0.YSIZE=100000|SPM1.LAYER=TOPSOLDER|SPM1.SHAPE=ROUNDEDRECTANGLE\
             |SPM1.XSIZE=10000|SPM1.YSIZE=20000|SPM1.CRPCT=150|SPM1.XOFFSET=-5000",
        ]);
        assert_eq!(got.unread, 0);
        assert_eq!(got.pads.len(), 1);
        let pad = &got.pads[0];
        assert_eq!(pad.pad, 3);
        assert_eq!(pad.slots.len(), 2);
        let paste = pad.slots[0];
        assert_eq!(paste.layer, Layer::TOP_PASTE);
        assert_eq!(paste.shape, SlotShape::Rectangle);
        assert_eq!((paste.width, paste.height), (20.0, 10.0));
        assert_eq!(paste.corner_pct, 50);
        assert_eq!((paste.offset_x, paste.offset_y), (0.0, 0.0));
        let mask = pad.slots[1];
        assert_eq!(mask.layer, Layer::TOP_SOLDER);
        assert_eq!(mask.corner_pct, 100);
        assert_eq!(mask.offset_x, -0.5);
    }

    /// With no `SPM0.` key, the old `S<n>.` keys are read; slots stop at
    /// the first `LAYER` that is not one of the four.
    #[test]
    fn the_old_prefix_is_read_and_slots_stop_at_another_layer() {
        let got = read(&[
            "|PRIMITIVEINDEX=0|S0.LAYER=BOTTOMPASTE|S0.SHAPE=ROUND|S0.XSIZE=10000\
             |S0.YSIZE=10000|S1.LAYER=MECHANICAL1|S1.SHAPE=ROUND|S1.XSIZE=1|S1.YSIZE=1",
        ]);
        assert_eq!(got.pads[0].slots.len(), 1);
        assert_eq!(got.pads[0].slots[0].layer, Layer::BOTTOM_PASTE);
    }

    /// A record whose pad or slot does not read is counted, and the others
    /// are kept; no stream is no shapes; a stream fault is one unread.
    #[test]
    fn unreadable_records_are_counted() {
        let got = read(&[
            "|PRIMITIVEINDEX=x|SPM0.LAYER=TOPPASTE|SPM0.SHAPE=ROUND|SPM0.XSIZE=1|SPM0.YSIZE=1",
            "|PRIMITIVEINDEX=1|SPM0.LAYER=TOPPASTE|SPM0.SHAPE=STAR|SPM0.XSIZE=1|SPM0.YSIZE=1",
            "|PRIMITIVEINDEX=2|SPM0.LAYER=TOPPASTE|SPM0.SHAPE=ROUND|SPM0.XSIZE=1.5|SPM0.YSIZE=1",
            "|PRIMITIVEINDEX=4|SPM0.LAYER=TOPSOLDER|SPM0.SHAPE=CUSTOM|SPM0.XSIZE=1|SPM0.YSIZE=1",
        ]);
        assert_eq!(got.unread, 3);
        assert_eq!(got.pads.len(), 1);
        assert_eq!(got.pads[0].pad, 4);
        assert_eq!(mask_shapes_read(Ok(None)), MaskShapes::default());
        let fault = mask_shapes_read(Err(crate::error::Error::Malformed("bad".into())));
        assert_eq!(fault.unread, 1);
    }
}

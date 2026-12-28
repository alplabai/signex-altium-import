//! Schematic notes (`RECORD=209`), parameter sets (`RECORD=43`) and
//! blankets (`RECORD=225`), #78. A parameter set owns parameter records
//! (`RECORD=41`) as a component does; a blanket lives in the `Additional`
//! stream. Layout notes: `docs/FORMAT_NOTES.md`, "Notes, parameter sets
//! and blankets".

use crate::params::Params;
use crate::sch::{Parameter, Pt, kind, loc, points};
use crate::sch_stream::Frame;

/// A sticky note: a framed block of text with an author.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Note {
    /// The frame's lower-left and upper-right corners, Y up, whichever
    /// order `Location` and `Corner` were stored in.
    pub low: Pt,
    pub high: Pt,
    /// The text with its escapes decoded ([`note_text`]).
    pub text: String,
    pub font_id: i64,
    /// Border, fill and text colours, BGR; black when not stored.
    pub color: u32,
    pub area_color: u32,
    pub text_color: u32,
    /// The gap between the frame and the text, in mils.
    pub margin: f64,
    /// 0 centred, 1 left, 2 right.
    pub alignment: i64,
    pub word_wrap: bool,
    pub clip: bool,
    pub author: String,
    pub collapsed: bool,
}

/// A parameter set: a directive flag on a wire and the parameters it owns.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ParameterSet {
    /// The flag's foot, on the wire (or on a blanket's outline).
    pub location: Pt,
    /// The flag's label; a caption only.
    pub name: String,
    /// Quarter turns counter-clockwise: 0 points along +X.
    pub orientation: u8,
    /// 0 large, 1 tiny.
    pub style: i64,
    pub color: u32,
    /// The parameter records the set owns, in record order.
    pub children: Vec<Parameter>,
}

impl ParameterSet {
    /// The text of the first child named `name`, compared without case.
    pub fn child(&self, name: &str) -> Option<&Parameter> {
        self.children
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(name))
    }

    /// Whether the set marks a differential pair: its first
    /// `DifferentialPair` child says `TRUE`, without case.
    pub fn is_diff_pair(&self) -> bool {
        self.child("DifferentialPair")
            .is_some_and(|c| c.text.text.trim().eq_ignore_ascii_case("TRUE"))
    }
}

/// A blanket: a polygon region whose parameter sets on its edge apply to
/// the nets inside.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Blanket {
    /// The outline's vertices, closed (the last joins the first).
    pub outline: Vec<Pt>,
    /// `Location` and `Corner`, the vertices' bounding box as stored.
    pub location: Pt,
    pub corner: Pt,
    pub color: u32,
    pub area_color: u32,
    /// 0 solid, 1 dashed, 2 dotted, 3 dash-dot.
    pub line_style: i64,
    pub collapsed: bool,
}

/// A BGR colour; 0 (black) when absent or unreadable.
fn color(p: &Params, key: &str) -> u32 {
    p.i64(key).and_then(|c| u32::try_from(c).ok()).unwrap_or(0)
}

/// A note's text: `~1` and a CR, LF or CRLF are line breaks, `~2` is `|`
/// and `~~` is `~`. Any other `~` is kept.
pub fn note_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '~' => match chars.peek() {
                Some('1') => {
                    chars.next();
                    out.push('\n');
                }
                Some('2') => {
                    chars.next();
                    out.push('|');
                }
                Some('~') => {
                    chars.next();
                    out.push('~');
                }
                _ => out.push('~'),
            },
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push('\n');
            }
            _ => out.push(c),
        }
    }
    out
}

pub(crate) fn note(p: &Params) -> Note {
    let (a, b) = (loc(p, "Location"), loc(p, "Corner"));
    let margin = p.sch_mils("TextMargin");
    Note {
        low: Pt::new(a.x.min(b.x), a.y.min(b.y)),
        high: Pt::new(a.x.max(b.x), a.y.max(b.y)),
        text: note_text(p.str("Text")),
        font_id: p.i64("FontID").unwrap_or(1),
        color: color(p, "Color"),
        area_color: color(p, "AreaColor"),
        text_color: color(p, "TextColor"),
        // Zero or absent: 5 units. The text frame's rule differs.
        margin: if margin == 0.0 { 50.0 } else { margin },
        alignment: p.i64("Alignment").unwrap_or(0),
        word_wrap: p.bool("WordWrap"),
        clip: p.bool("ClipToRect"),
        author: p.string("Author"),
        collapsed: p.bool("Collapsed"),
    }
}

pub(crate) fn parameter_set(p: &Params) -> ParameterSet {
    ParameterSet {
        location: loc(p, "Location"),
        name: p.string("Name"),
        orientation: (p.i64("Orientation").unwrap_or(0) & 3) as u8,
        style: p.i64("Style").unwrap_or(0),
        color: color(p, "Color"),
        children: Vec::new(),
    }
}

fn blanket(p: &Params) -> Blanket {
    let mut outline = points(p);
    // More vertices, numbered on from LocationCount + 1.
    let keys = i64::try_from(p.iter().count()).unwrap_or(i64::MAX);
    let extra = p.i64("EXTRALOCATIONCOUNT").unwrap_or(0).clamp(0, keys);
    let first = i64::try_from(outline.len()).unwrap_or(0) + 1;
    outline.extend(
        (first..first + extra)
            .map(|i| Pt::new(p.sch_mils(&format!("EX{i}")), p.sch_mils(&format!("EY{i}")))),
    );
    let style = p.i64("LineStyle").unwrap_or(0);
    let ext = p.i64("LineStyleExt").unwrap_or(0);
    Blanket {
        outline,
        location: loc(p, "Location"),
        corner: loc(p, "Corner"),
        color: color(p, "Color"),
        area_color: color(p, "AreaColor"),
        line_style: style.max(ext),
        collapsed: p.bool("Collapsed"),
    }
}

/// The `RECORD=` number of the owner of a parameter `name` that neither a
/// component nor a parameter set holds, when its value is lost: `None` for
/// a pin's `PinUniqueId`, the pin's identity in the source, as a record's
/// `UniqueID` is (#78). -1 when `owner` names no record of `records`.
pub(crate) fn unowned_parameter(
    records: &[Frame],
    owner: Option<usize>,
    name: &str,
) -> Option<i64> {
    let kind = match owner.and_then(|o| records.get(o)) {
        Some(Frame::Text(p)) => p.i64("RECORD").unwrap_or(-1),
        _ => -1,
    };
    let identity = kind == crate::sch::kind::PIN && name.eq_ignore_ascii_case("PinUniqueId");
    (!identity).then_some(kind)
}

/// The records of a library symbol stream read so far, by frame index (the
/// component is 0; a binary frame is a pin), for what the symbol takes of
/// them (#78).
#[derive(Default)]
pub(crate) struct SymbolRecords {
    kinds: Vec<i64>,
    /// Frames of notes, parameter sets and blankets, which are not lifted.
    unlifted: Vec<usize>,
}

impl SymbolRecords {
    pub(crate) fn push(&mut self, rec: i64) {
        self.kinds.push(rec);
    }

    /// Whether the symbol reads the last pushed record, of kind `rec`. A
    /// note, parameter set or blanket is counted in `skipped` instead. A
    /// parameter that names an owner (its own name none, or 0) is that
    /// owner's: dropped with a record counted already, not counted for a
    /// pin's `PinUniqueId` (as [`unowned_parameter`]), else counted.
    pub(crate) fn symbol_reads(
        &mut self,
        rec: i64,
        p: &Params,
        skipped: &mut std::collections::HashMap<i64, usize>,
    ) -> bool {
        let index = self.kinds.len().saturating_sub(1);
        if matches!(rec, kind::PARAMETER_SET | kind::NOTE | kind::BLANKET) {
            self.unlifted.push(index);
            *skipped.entry(rec).or_default() += 1;
            return false;
        }
        let owner = p.i64("OwnerIndex").filter(|o| *o > 0);
        if rec != kind::PARAMETER || owner.is_none() {
            return true;
        }
        let owner = owner.and_then(|o| usize::try_from(o).ok());
        let counted = owner.is_some_and(|o| self.unlifted.contains(&o));
        let pin_id = owner.and_then(|o| self.kinds.get(o)) == Some(&kind::PIN)
            && p.str("Name").eq_ignore_ascii_case("PinUniqueId");
        if !counted && !pin_id {
            *skipped.entry(rec).or_default() += 1;
        }
        false
    }
}

/// The blankets of both lists (each without its header frame).
pub(crate) fn blankets(main: &[Frame], additional: &[Frame]) -> Vec<Blanket> {
    let text = |f: &Frame| match f {
        Frame::Text(p) => Some(p.clone()),
        Frame::Binary(_) => None,
    };
    let all = main.iter().chain(additional).filter_map(text);
    all.filter(|p| p.i64("RECORD") == Some(kind::BLANKET))
        .map(|p| blanket(&p))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_escapes_decode() {
        assert_eq!(note_text("a~1b~2c~~d~3"), "a\nb|c~d~3");
        assert_eq!(note_text("a\r\nb\rc\nd~1~1"), "a\nb\nc\nd\n\n");
    }

    /// The frame is ordered whatever the corner order; an absent margin
    /// is 50 mil; colours default to black.
    #[test]
    fn a_note_reads_its_frame_and_defaults() {
        let p = Params::parse(
            b"|RECORD=209|Location.X=300|Location.Y=100|Corner.X=100|Corner.Y=200|Text=Hi~1there|Author=Me|Alignment=1|WordWrap=T|",
        );
        let n = note(&p);
        assert_eq!(
            (n.low, n.high),
            (Pt::new(1000.0, 1000.0), Pt::new(3000.0, 2000.0))
        );
        assert_eq!(n.text, "Hi\nthere");
        assert_eq!((n.margin, n.alignment, n.font_id), (50.0, 1, 1));
        assert_eq!((n.color, n.area_color, n.text_color), (0, 0, 0));
        assert!(n.word_wrap && !n.clip && !n.collapsed);
        assert_eq!(n.author, "Me");
        let p = Params::parse(b"|RECORD=209|TextMargin=2|TextMargin_Frac=50000|");
        assert_eq!(note(&p).margin, 25.0);
    }

    /// The pair test reads the first DifferentialPair child, without case.
    #[test]
    fn a_set_is_a_pair_by_its_first_pair_child() {
        let child = |name: &str, text: &str| Parameter {
            name: name.into(),
            text: crate::sch::Text {
                text: text.into(),
                ..Default::default()
            },
            mirrored: false,
        };
        let mut set = ParameterSet::default();
        set.children.push(child("differentialpair", "true"));
        set.children.push(child("DifferentialPair", "False"));
        assert!(set.is_diff_pair());
        set.children.remove(0);
        assert!(!set.is_diff_pair());
    }

    /// Extra vertices follow the counted ones; the line style is the larger
    /// of the two keys.
    #[test]
    fn a_blanket_reads_its_extra_vertices_and_style() {
        let p = Params::parse(
            b"|RECORD=225|LocationCount=2|X1=10|Y1=20|X2=30|Y2=20|EXTRALOCATIONCOUNT=1|EX3=30|EY3=40|LineStyle=1|LineStyleExt=3|",
        );
        let b = blanket(&p);
        assert_eq!(
            b.outline,
            [
                Pt::new(100.0, 200.0),
                Pt::new(300.0, 200.0),
                Pt::new(300.0, 400.0)
            ]
        );
        assert_eq!(b.line_style, 3);
    }
}

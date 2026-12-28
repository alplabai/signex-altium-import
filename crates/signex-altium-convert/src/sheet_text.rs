//! Angle and justification of text, from the source's convention to Signex's.
//!
//! The source turns text counter-clockwise on the sheet, whatever it belongs
//! to. Signex draws it clockwise, and turns and mirrors a part's text with the
//! part. Rules and limits: `docs/CONVERSION.md`, "Text on a sheet".

use altium_format::sch::{Justification, SheetSetup, Text};
use signex_types::schematic::{HAlign, TextProp, TextStyle, VAlign};

use crate::sch::Frame;
use crate::units::{MM_PER_PT, deg};

/// An angle in degrees with the justification that goes with it.
pub(crate) type Style = (f64, HAlign, VAlign);

/// A part's Signex `(rotation, mirror_x, mirror_y)`.
pub(crate) type Turn = (f64, bool, bool);

pub(crate) fn justify(j: Justification) -> (HAlign, VAlign) {
    let h = match j.horizontal() {
        -1 => HAlign::Left,
        0 => HAlign::Center,
        _ => HAlign::Right,
    };
    let v = match j.vertical() {
        -1 => VAlign::Bottom,
        0 => VAlign::Center,
        _ => VAlign::Top,
    };
    (h, v)
}

fn flip_h(h: HAlign) -> HAlign {
    match h {
        HAlign::Left => HAlign::Right,
        HAlign::Center => HAlign::Center,
        HAlign::Right => HAlign::Left,
    }
}

fn flip_v(v: VAlign) -> VAlign {
    match v {
        VAlign::Top => VAlign::Bottom,
        VAlign::Center => VAlign::Center,
        VAlign::Bottom => VAlign::Top,
    }
}

/// Text that belongs to the sheet: net labels and notes. A half turn becomes
/// upright text over the same box.
pub(crate) fn free(t: &Text) -> Style {
    let (h, v) = justify(t.justification);
    match t.orientation & 3 {
        0 => (0.0, h, v),
        1 => (270.0, h, v),
        2 => (0.0, flip_h(h), flip_v(v)),
        _ => (90.0, h, v),
    }
}

/// Text of a part placed by `turn`, its fields and the text in its body:
/// the stored style that Signex's `readable_text_style` draws over the box the
/// source draws. Signex has one vertical reading direction for such text, down,
/// so text that reads up keeps its box and reads down.
pub(crate) fn on_part(t: &Text, (rotation, mirror_x, mirror_y): Turn) -> Style {
    let (h, v) = justify(t.justification);
    let (drawn, h, v) = match t.orientation & 3 {
        0 => (0.0, h, v),
        1 => (90.0, flip_h(h), flip_v(v)),
        2 => (0.0, flip_h(h), flip_v(v)),
        _ => (90.0, h, v),
    };
    (
        deg(drawn - rotation),
        if mirror_y { flip_h(h) } else { h },
        if mirror_x { flip_v(v) } else { v },
    )
}

/// A port or off-sheet flag whose body runs away from its point in direction
/// `turns` (quarter turns counter-clockwise from the right). The canvas reads
/// the direction from the angle, the page export from the justification.
pub(crate) fn flag(turns: u8) -> (f64, HAlign) {
    match turns & 3 {
        0 => (0.0, HAlign::Left),
        1 => (270.0, HAlign::Left),
        2 => (180.0, HAlign::Right),
        _ => (90.0, HAlign::Right),
    }
}

/// A placed field of a part, with its font's bold and italic, and its font's
/// rotation added to its orientation (#129).
pub(crate) fn field(t: &Text, turn: Turn, frame: &Frame, setup: &SheetSetup) -> TextProp {
    let (rotation, justify_h, justify_v) = on_part(&turned_by_font(t, setup), turn);
    TextProp {
        font_family: family(setup, t.font_id),
        style: style(setup, t.font_id),
        position: frame.world(t.location),
        rotation,
        font_size: setup.font_size(t.font_id) * MM_PER_PT,
        justify_h,
        justify_v,
        hidden: t.hidden,
    }
}

/// The bold and italic of font `font_id` (#129); plain when the sheet's font
/// table has no such font.
pub(crate) fn style(setup: &SheetSetup, font_id: i64) -> TextStyle {
    setup
        .font(font_id)
        .map_or_else(TextStyle::default, |font| TextStyle {
            bold: font.bold,
            italic: font.italic,
        })
}

/// The rotation of font `font_id` in quarter turns, counted as a text's
/// orientation is (#129): 0 for none or no such font, `None` for an angle
/// between quarter turns. The font turns the same way as the orientation,
/// counter-clockwise (an assumption no sample has confirmed yet).
pub(crate) fn font_quarters(setup: &SheetSetup, font_id: i64) -> Option<u8> {
    let turn = setup.font(font_id).map_or(0, |font| font.rotation);
    let turn = turn.rem_euclid(360);
    (turn % 90 == 0).then_some((turn / 90) as u8)
}

/// `t` with its font's rotation added to its orientation (#129), so the one
/// placement rule (`on_part`, `free`) turns it. A font turned between
/// quarter turns adds nothing; it is reported.
pub(crate) fn turned_by_font(t: &Text, setup: &SheetSetup) -> Text {
    let quarters = font_quarters(setup, t.font_id).unwrap_or(0);
    Text {
        orientation: (t.orientation + quarters) & 3,
        ..t.clone()
    }
}

/// The family a text written in font `font_id` carries: `None` for the
/// sheet's default family, so a default-font text keeps its bytes (#106).
pub(crate) fn family(setup: &SheetSetup, font_id: i64) -> Option<String> {
    setup.font_family(font_id).map(str::to_owned)
}

/// What a Signex text can hold of its source font besides the size.
#[derive(Clone, Copy)]
pub(crate) enum Holds {
    /// A label, a port, an off-sheet connector, a power port's net name, a
    /// text frame or a note: the family, bold and italic (#129). A font
    /// rotation is not carried: a flag turns by quarters with its body, and a
    /// box would turn with its text.
    Style,
    /// A part's designator, value or parameter text, or free text: the
    /// family, bold and italic, and a font rotation of whole quarter turns
    /// added to its orientation (#129).
    StyleAndTurn,
    /// A symbol body's text: bold and italic, not the family.
    BoldItalic,
    /// A sheet symbol's name, file name or entry: no style at all.
    Nothing,
}

/// Report, for one text, the style of its font that Signex cannot hold:
/// bold, italic or the family (per `holds`), underline, and a font
/// rotation. `kind` names the text (`designator`, `net label`), `words` is
/// what it says.
pub(crate) fn report_style(
    setup: &SheetSetup,
    font_id: i64,
    holds: Holds,
    what: (&str, &str),
    report: &mut crate::report::Report,
) {
    report_style_fixed(setup, font_id, holds, None, what, report);
}

/// [`report_style`] for a text Signex writes at the fixed size `fixed_mm`
/// (a port, a power port's net name, an off-sheet connector, a sheet
/// symbol's texts): the source size is lost too where it differs.
pub(crate) fn report_style_fixed(
    setup: &SheetSetup,
    font_id: i64,
    holds: Holds,
    fixed_mm: Option<f64>,
    (kind, words): (&str, &str),
    report: &mut crate::report::Report,
) {
    let Some(font) = setup.font(font_id) else {
        return;
    };
    let mut lost = Vec::new();
    let size_mm = font.size * MM_PER_PT;
    lost.extend(
        fixed_mm
            .is_some_and(|f| (size_mm - f).abs() > 1e-6)
            .then_some("size"),
    );
    match holds {
        Holds::Style | Holds::StyleAndTurn => {}
        Holds::BoldItalic => {
            lost.extend(setup.font_family(font_id).map(|_| "family"));
        }
        Holds::Nothing => {
            lost.extend(setup.font_family(font_id).map(|_| "family"));
            lost.extend(font.bold.then_some("bold"));
            lost.extend(font.italic.then_some("italic"));
        }
    }
    lost.extend(font.underline.then_some("underline"));
    let turn_kept = matches!(holds, Holds::StyleAndTurn) && font_quarters(setup, font_id).is_some();
    lost.extend((font.rotation != 0 && !turn_kept).then_some("rotation"));
    if lost.is_empty() {
        return;
    }
    report.warn_detail(
        "sch.text_style_not_carried",
        format!("text style not carried: {}", lost.join(", ")),
        serde_json::json!({
            "kind": kind,
            "text": words,
            "font": font.family,
            "lost": lost,
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use signex_types::schematic::readable_text_style;

    /// The corners of a 10 x 2 text at the origin, Y down, drawn with `style`
    /// as Signex draws it: clockwise.
    fn drawn_box((rotation, h, v): Style) -> [i64; 4] {
        let x = match h {
            HAlign::Left => 0.0,
            HAlign::Center => -5.0,
            HAlign::Right => -10.0,
        };
        let y = match v {
            VAlign::Top => 0.0,
            VAlign::Center => -1.0,
            VAlign::Bottom => -2.0,
        };
        let (s, c) = rotation.to_radians().sin_cos();
        let turn = |(x, y): (f64, f64)| (x * c - y * s, x * s + y * c);
        let pts = [(x, y), (x + 10.0, y), (x, y + 2.0), (x + 10.0, y + 2.0)].map(turn);
        let edge = |pick: fn(&(f64, f64)) -> f64, sign: f64| {
            let far = pts.iter().map(|p| pick(p) * sign).fold(f64::MIN, f64::max);
            (far * sign * 100.0).round() as i64
        };
        [
            edge(|p| p.0, -1.0),
            edge(|p| p.1, -1.0),
            edge(|p| p.0, 1.0),
            edge(|p| p.1, 1.0),
        ]
    }

    /// The box the source draws: its justification, turned counter-clockwise.
    fn source_box(t: &Text) -> [i64; 4] {
        let (h, v) = justify(t.justification);
        drawn_box((-90.0 * f64::from(t.orientation), h, v))
    }

    fn texts() -> impl Iterator<Item = Text> {
        (0..4u8).flat_map(|orientation| {
            (0..9u8).map(move |j| Text {
                orientation,
                justification: Justification(j),
                ..Default::default()
            })
        })
    }

    #[test]
    fn part_text_covers_the_source_box_in_all_eight_placements() {
        for quarter in 0..4u8 {
            for mirrored in [false, true] {
                let turn = crate::sch::placement(quarter, mirrored);
                for t in texts() {
                    let (rotation, h, v) = on_part(&t, turn);
                    let drawn = readable_text_style(turn.0 + rotation, h, v, turn.1, turn.2);
                    assert_eq!(drawn_box(drawn), source_box(&t), "{turn:?} {t:?}");
                    // Level text stays level, vertical text vertical.
                    let vertical = t.orientation % 2 == 1;
                    assert_eq!(drawn.0, if vertical { 90.0 } else { 0.0 });
                }
            }
        }
    }

    #[test]
    fn free_text_covers_the_source_box() {
        for t in texts() {
            let style = free(&t);
            assert_eq!(drawn_box(style), source_box(&t), "{t:?}");
            assert!(style.0 != 180.0, "upside down");
        }
        // Text that reads up reads up.
        let up = Text {
            orientation: 1,
            ..Default::default()
        };
        assert_eq!(free(&up).0, 270.0);
    }

    #[test]
    fn a_font_rotation_counts_in_quarter_turns() {
        use altium_format::sch::Font;
        let setup = |rotation: i64| SheetSetup {
            fonts: std::collections::HashMap::from([(
                1,
                Font {
                    rotation,
                    ..Default::default()
                },
            )]),
            ..Default::default()
        };
        let quarters = |rotation| font_quarters(&setup(rotation), 1);
        assert_eq!(quarters(0), Some(0));
        assert_eq!(quarters(90), Some(1));
        assert_eq!(quarters(270), Some(3));
        assert_eq!(quarters(-90), Some(3));
        assert_eq!(quarters(450), Some(1));
        assert_eq!(quarters(45), None);
        // A font the table lacks turns nothing.
        assert_eq!(font_quarters(&setup(90), 7), Some(0));
        let t = Text {
            orientation: 3,
            font_id: 1,
            ..Default::default()
        };
        assert_eq!(turned_by_font(&t, &setup(180)).orientation, 1);
        assert_eq!(turned_by_font(&t, &setup(45)).orientation, 3);
    }
}

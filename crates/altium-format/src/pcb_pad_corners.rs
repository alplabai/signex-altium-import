//! A pad's shape and corner percentage on each face (#54): the per-layer
//! block keeps a corner percentage for every copper layer (index 0 the top,
//! 31 the bottom); a face is a rounded rectangle when its main or per-layer
//! shape is 9, or its main shape code is 4 and it has a percentage. Layout:
//! `docs/FORMAT_NOTES.md`, "Pad shapes and corners".

use crate::pcb::{Pad, PadShape};

/// A main shape code read as round that is a shape of its own: an arc, a
/// thermal shape no Signex pad has (`docs/FORMAT_NOTES.md`).
const SHAPE_CODE_ARC: u8 = 5;

/// A main shape code that is a rounded rectangle with a corner percentage,
/// else round.
const SHAPE_CODE_ROUNDED: u8 = 4;

/// The per-layer shape of a rounded rectangle.
const ALT_ROUNDED: u8 = 9;

/// The per-layer index of the bottom face.
const BOTTOM: usize = 31;

/// Give pad `p` the shape and corner percentage of each face from its
/// per-layer block: per-layer shapes `alt`, when the block has them, and
/// corner percentages `radius`. A face that is a rounded rectangle takes
/// its own percentage, also when only its main shape code (9) says so.
pub(crate) fn apply_corners(p: &mut Pad, alt: Option<&[u8]>, radius: &[u8]) {
    let faces = [
        (false, 0, p.shape_codes[0]),
        (true, BOTTOM, p.shape_codes[2]),
    ];
    for (bottom, i, code) in faces {
        let pct = radius.get(i).copied().unwrap_or(0);
        let alt_rounded = alt.is_some_and(|a| a.get(i) == Some(&ALT_ROUNDED));
        let (shape, corner) = if bottom {
            (&mut p.shape_bottom, &mut p.corner_radius_pct_bottom)
        } else {
            (&mut p.shape_top, &mut p.corner_radius_pct)
        };
        if alt_rounded || (code == SHAPE_CODE_ROUNDED && pct > 0) {
            *shape = PadShape::RoundedRect;
        }
        if *shape == PadShape::RoundedRect {
            *corner = pct;
        }
    }
}

impl Pad {
    /// The shape of the pad's bottom face when `bottom`, else its top.
    pub fn face_shape(&self, bottom: bool) -> PadShape {
        if bottom {
            self.shape_bottom
        } else {
            self.shape_top
        }
    }

    /// The corner percentage of the pad's bottom face when `bottom`, else
    /// its top (percent of the shorter side's half).
    pub fn corner_pct(&self, bottom: bool) -> u8 {
        if bottom {
            self.corner_radius_pct_bottom
        } else {
            self.corner_radius_pct
        }
    }

    /// Whether a face is a rounded rectangle and the two faces' corner
    /// percentages differ: a Signex pad keeps one corner.
    pub fn corners_differ(&self) -> bool {
        let rounded = [false, true].map(|b| self.face_shape(b) == PadShape::RoundedRect);
        rounded.contains(&true) && self.corner_pct(false) != self.corner_pct(true)
    }

    /// The face (bottom when `true`) whose main shape code is an arc.
    pub fn arc_faces(&self) -> Vec<bool> {
        [(false, 0), (true, 2)]
            .into_iter()
            .filter(|(_, i)| self.shape_codes[*i] == SHAPE_CODE_ARC)
            .map(|(bottom, _)| bottom)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pad(codes: [u8; 3]) -> Pad {
        Pad {
            shape_codes: codes,
            shape_top: PadShape::from_code(codes[0]),
            shape_bottom: PadShape::from_code(codes[2]),
            ..Default::default()
        }
    }

    fn radii(top: u8, bottom: u8) -> Vec<u8> {
        let mut r = vec![0; 32];
        (r[0], r[BOTTOM]) = (top, bottom);
        r
    }

    #[test]
    fn a_bottom_only_rounded_rectangle_keeps_its_own_corner() {
        let mut p = pad([2, 2, 2]);
        let mut alt = vec![2; 32];
        alt[BOTTOM] = ALT_ROUNDED;
        apply_corners(&mut p, Some(&alt), &radii(0, 30));
        assert_eq!((p.shape_top, p.corner_pct(false)), (PadShape::Rect, 0));
        assert_eq!(p.face_shape(true), PadShape::RoundedRect);
        assert_eq!(p.corner_pct(true), 30);
    }

    #[test]
    fn each_face_keeps_its_own_percentage() {
        let mut p = pad([1, 1, 1]);
        let alt = vec![ALT_ROUNDED; 32];
        apply_corners(&mut p, Some(&alt), &radii(50, 20));
        assert_eq!((p.corner_pct(false), p.corner_pct(true)), (50, 20));
        assert!(p.corners_differ());
        let mut same = pad([1, 1, 1]);
        apply_corners(&mut same, Some(&alt), &radii(50, 50));
        assert!(!same.corners_differ());
    }

    /// A face whose main code is 9 keeps its own percentage although its
    /// per-layer shape is not 9.
    #[test]
    fn a_code_9_face_takes_its_percentage_without_a_per_layer_9() {
        let mut p = pad([9, 9, 9]);
        apply_corners(&mut p, Some(&[1; 32]), &radii(40, 25));
        assert_eq!(
            (p.shape_top, p.corner_pct(false)),
            (PadShape::RoundedRect, 40)
        );
        assert_eq!(
            (p.shape_bottom, p.corner_pct(true)),
            (PadShape::RoundedRect, 25)
        );
    }

    /// Code 4 is a rounded rectangle with its face's percentage, round
    /// without one (and without a per-layer block).
    #[test]
    fn code_4_is_rounded_with_a_percentage_else_round() {
        let mut p = pad([4, 4, 4]);
        apply_corners(&mut p, None, &radii(40, 0));
        assert_eq!(p.shape_top, PadShape::RoundedRect);
        assert_eq!(p.corner_pct(false), 40);
        assert_eq!(p.shape_bottom, PadShape::Round);
        assert_eq!(pad([4, 4, 4]).shape_top, PadShape::Round);
    }

    /// Code 5, an arc, reads as round and is named by its face.
    #[test]
    fn code_5_reads_as_round_and_is_named() {
        let p = pad([5, 1, 1]);
        assert_eq!(p.shape_top, PadShape::Round);
        assert_eq!(p.arc_faces(), [false]);
        assert_eq!(pad([1, 1, 5]).arc_faces(), [true]);
        assert!(pad([1, 1, 1]).arc_faces().is_empty());
    }
}

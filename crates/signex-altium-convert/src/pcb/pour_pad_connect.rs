//! A pour connect rule for the pads of some placed parts (#200):
//! `HasFootprint('<pattern>')` on the objects' side (scope 1), a pour it
//! fits on the other. Each pour holds one style, from the rule that covers
//! all its pads; a pad such a rule above that one covers takes the rule's
//! style and values as its own (`PadThermal`) where they join it otherwise
//! than the pour. The pad's own values decide how every pour of its net
//! joins it, the plane pours too, so a pad that meets a plane which would
//! then join it otherwise than the plane rules say keeps following the
//! pours, reported. Mapping: `docs/CONVERSION.md`, "Pour rules".

use std::collections::BTreeMap;

use altium_format::pcb::PcbDoc;
use altium_format::pcb_rules::Rule;
use signex_sketch::geom::{Point2, point_in_polygon};
use signex_types::pad_thermal::{PadConnect, PadThermal, is_spoke_count, is_thermal_length};
use signex_types::pcb::{PcbBoard, Zone};

use super::super::{Frame, pad_net};
use super::{
    PourRules, SIGNEX_SPOKE_ANGLE, SURFACE, THROUGH, name, per_kind, push_unread, scope, style,
};
use crate::report::Report;
use crate::rule_scope::{FootprintScope, PadFacts, board_facts};
use crate::units::mm;

/// A connect rule for the pads of the parts its `HasFootprint` scope names.
pub(super) type PartRule<'a> = (&'a Rule, FootprintScope);

/// The rule for some parts' pads `rule` is, when its objects' side is one
/// `HasFootprint(...)`.
pub(super) fn part_rule(rule: &Rule) -> Option<PartRule<'_>> {
    FootprintScope::of(&scope(rule, 1)).map(|s| (rule, s))
}

/// What each pad of `doc` is as a scope asks it, when some connect rule of
/// `rules` is for some parts' pads; else none are needed.
pub(super) fn facts_for(doc: &PcbDoc, rules: &[&Rule]) -> Vec<PadFacts> {
    if rules.iter().any(|r| part_rule(r).is_some()) {
        board_facts(doc)
    } else {
        Vec::new()
    }
}

impl PourRules<'_> {
    /// Give each pad `zone` joins that the scope of a rule of `by_part`
    /// holds for (the first, by priority) that rule's style and values as
    /// its own, where they join it otherwise than the pour.
    pub(super) fn part_pads(&mut self, by_part: &[PartRule<'_>], zone: &Zone) {
        if by_part.is_empty() {
            return;
        }
        for (i, through) in self.pads_in(zone) {
            let Some(facts) = self.facts.get(i) else {
                continue;
            };
            let Some((rule, _)) = by_part.iter().find(|(_, s)| s.holds(facts)) else {
                continue;
            };
            let Some(own) = self.pad_values(rule, through) else {
                continue;
            };
            if zone.pour_relief(&own) != zone.pour_relief(&PadThermal::RULE) {
                self.pad_thermals.insert(i, own);
            }
        }
    }

    /// The values `rule` gives one pad, of its kind where the rule sets
    /// them per kind; `None` when its style does not read. A relief value
    /// that does not read follows the pour and is said.
    fn pad_values(&mut self, rule: &Rule, through: bool) -> Option<PadThermal> {
        let kind = match (per_kind(rule), through) {
            (false, _) => "",
            (true, true) => THROUGH,
            (true, false) => SURFACE,
        };
        let style = style(rule, kind);
        if style.eq_ignore_ascii_case("Direct") {
            return Some(PadThermal {
                connect: PadConnect::Direct,
                ..PadThermal::RULE
            });
        }
        if !style.eq_ignore_ascii_case("Relief") {
            push_unread(&mut self.notes.unread, name(rule), "CONNECTSTYLE");
            return None;
        }
        let key = |field: &str| format!("{kind}{field}");
        let mut length = |field: &'static str| {
            let mils = rule.params.pcb_mils(&key(field));
            let value = mils.filter(|v| v.is_finite()).map(mm);
            let value = value.filter(|v| is_thermal_length(*v));
            if value.is_none() {
                push_unread(&mut self.notes.unread, name(rule), field);
            }
            value
        };
        let air_gap = length("AIRGAPWIDTH");
        let spoke_width = length("RELIEFCONDUCTORWIDTH");
        let entries = rule.params.str(&key("RELIEFENTRIES")).trim().to_string();
        let spokes = entries.parse::<u8>().ok().filter(|n| is_spoke_count(*n));
        let angle = rule.params.str(&key("POLYGONRELIEFANGLE")).trim();
        let odd_angle = !angle.is_empty() && !angle.eq_ignore_ascii_case(SIGNEX_SPOKE_ANGLE);
        let odd_entries = !entries.is_empty() && spokes.is_none();
        if (odd_entries || odd_angle) && !self.notes.spokes.iter().any(|(n, _, _)| *n == name(rule))
        {
            let note = (name(rule), entries, angle.to_string());
            self.notes.spokes.push(note);
        }
        Some(PadThermal {
            air_gap,
            spoke_width,
            spokes,
            connect: PadConnect::Relief,
        })
    }
}

/// Where the pads of the board's file are on the board: slot and place in
/// the footprint's pads, by the pad's place in the file.
pub(crate) type PadSlots<'s> = &'s [Option<(usize, usize)>];

/// Give each pad in `thermals` (by its place in `doc`) its values, unless
/// a plane of `planes` it meets would then join it otherwise than on its
/// own plane rules: such a pad keeps following the pours, and the board
/// says so once (`pcb.pad_connect_plane`).
pub(crate) fn give_pad_thermals(
    thermals: BTreeMap<usize, PadThermal>,
    doc: &PcbDoc,
    at: PadSlots<'_>,
    planes: &[Zone],
    board: &mut PcbBoard,
    report: &mut Report,
) {
    let frame = Frame::for_doc(doc);
    let mut kept = Vec::new();
    for (i, own) in thermals {
        let Some((slot, k)) = at.get(i).copied().flatten() else {
            continue;
        };
        if let Some(plane) = plane_differing(doc, &frame, i, &own, planes) {
            let fp = &board.footprints[slot];
            let pad = &fp.pads[k];
            kept.push(serde_json::json!({
                "component": fp.reference,
                "pad": pad.number,
                "plane": plane,
            }));
            continue;
        }
        board.footprints[slot].pads[k].thermal = own;
    }
    if !kept.is_empty() {
        report.warn_detail(
            "pcb.pad_connect_plane",
            PAD_CONNECT_PLANE,
            serde_json::json!({ "pads": kept }),
        );
    }
}

/// The layer of the first plane of `planes` that pad `i` of `doc`, a
/// plated through-hole pad of the plane's net with its centre on it, would
/// join otherwise with `own` than it does now.
fn plane_differing<'p>(
    doc: &PcbDoc,
    frame: &Frame,
    i: usize,
    own: &PadThermal,
    planes: &'p [Zone],
) -> Option<&'p str> {
    let pad = doc.primitives.pads.get(i)?;
    if pad.hole <= 0.0 || !pad.plated {
        return None;
    }
    let net = pad_net(doc, pad.common.net)?.number;
    let at = frame.world(pad.position);
    let at = Point2::new(at.x, at.y);
    let on = |z: &&Zone| {
        let outline: Vec<Point2> = z.outline.iter().map(|p| Point2::new(p.x, p.y)).collect();
        z.net == net && point_in_polygon(at, &outline)
    };
    let differs = |z: &&Zone| z.pour_relief(own) != z.pour_relief(&PadThermal::RULE);
    let plane = planes.iter().filter(on).find(differs)?;
    Some(plane.layer.as_str())
}

pub(crate) const PAD_CONNECT_PLANE: &str = "a pour connect rule for some parts' pads is not \
     carried on pads that meet a plane of their net the rule would join otherwise than the plane \
     rules: a pad's own connect style holds for the planes too, so these pads follow the pours";

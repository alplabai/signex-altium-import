//! A pour connect rule for the pads of some placed parts (#200):
//! `HasFootprint('<pattern>')` on the objects' side (scope 1), a pour it
//! fits on the other. Each pour holds one style, from the rule that covers
//! all its pads; a pad such a rule above that one covers takes the rule's
//! style and values as its own (`PadThermal`) where they join it otherwise
//! than the pour. Mapping: `docs/CONVERSION.md`, "Pour rules".

use altium_format::pcb_rules::Rule;
use signex_types::pad_thermal::{PadConnect, PadThermal, is_spoke_count, is_thermal_length};
use signex_types::pcb::Zone;

use super::{
    PourRules, SIGNEX_SPOKE_ANGLE, SURFACE, THROUGH, name, per_kind, push_unread, scope, style,
};
use crate::units::mm;

/// The footprint pattern of `HasFootprint('<pattern>')`, when the text is
/// exactly that.
pub(super) fn has_footprint(text: &str) -> Option<&str> {
    let inner = (text.trim().strip_prefix("HasFootprint(")?)
        .strip_suffix(')')?
        .trim();
    inner.strip_prefix('\'')?.strip_suffix('\'')
}

/// Whether `rule`'s objects' side names the footprint pattern `pattern`,
/// letter case aside as for a net name.
fn names_pattern(rule: &Rule, pattern: &str) -> bool {
    has_footprint(&scope(rule, 1)).is_some_and(|p| p.eq_ignore_ascii_case(pattern))
}

impl PourRules<'_> {
    /// Give each pad `zone` joins whose part's footprint a rule of
    /// `by_part` names (the first, by priority) that rule's style and
    /// values as its own, where they join it otherwise than the pour.
    pub(super) fn part_pads(&mut self, by_part: &[&Rule], zone: &Zone) {
        if by_part.is_empty() {
            return;
        }
        let doc = self.doc;
        for (i, through) in self.pads_in(zone) {
            let pad = &doc.primitives.pads[i];
            let part = (pad.common.component).and_then(|c| doc.components.get(usize::from(c)));
            let Some(part) = part else {
                continue;
            };
            let Some(rule) = by_part.iter().find(|r| names_pattern(r, &part.pattern)) else {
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

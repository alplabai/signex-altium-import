//! A board via's solder mask tenting and expansions (#169), side by side.
//! A via on its own mask settings (mode 2) keeps its tent bits and its own
//! expansions; one that follows the rules takes the tenting and expansion
//! of the solder mask rule that covers it, its own bit for a side the rule
//! saved no tenting for. A side the via does not reach opens nothing. The
//! mapping is in `docs/CONVERSION.md`, "Via solder mask tenting".

use altium_format::pcb::{self as apcb, Layer, PcbDoc};
use altium_format::pcb_rules::{Rule, SOLDER_MASK_EXPANSION};
use signex_types::pcb_pad_mask::{MaskKind, MaskValue};
use signex_types::pcb_route_attrs::{MaskExpansion, ViaAttributes, ViaMaskSide};

use crate::board_mask::same;
use crate::board_scoped_rules::default_mils;
use crate::report::Report;
use crate::rule_scope::{Choice, RuleChoice, via_facts};
use crate::units::mm;

/// What decides a via's mask.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Cover {
    /// Its own settings (mode 2).
    Own,
    /// The solder mask rule at that place among the board's rules.
    Rule(usize),
    /// No rule covers it, and none was skipped.
    Default,
    /// It follows the rules, but which one covers it is not known: the
    /// rules do not read whole (`unread`), or a rule before the match was
    /// skipped (`undecided`).
    Unknown(&'static str),
}

/// The solder mask of every via of a board, decided once.
pub(super) struct ViaMasks {
    covers: Vec<Cover>,
    /// The board's solder mask value: what a side on the rule takes.
    board: MaskValue,
    /// How many vias follow the rules but saved another expansion than
    /// the one they take ([`saved_differs`]).
    cache_differs: usize,
}

impl ViaMasks {
    /// What decides each via of `doc`, whose board-wide solder mask value
    /// is `board`.
    pub(super) fn new(doc: &PcbDoc, board: MaskValue) -> Self {
        let vias = &doc.primitives.vias;
        let mut covers = vec![Cover::Own; vias.len()];
        if vias.iter().any(|v| !v.mask.is_own()) {
            let facts = via_facts(doc);
            let mut rules = RuleChoice::new(&doc.rules.rules, SOLDER_MASK_EXPANSION, "solder_mask");
            for ((cover, v), f) in covers.iter_mut().zip(vias).zip(&facts) {
                *cover = match (v.mask.is_own(), doc.rules.unread) {
                    (true, _) => Cover::Own,
                    (false, true) => Cover::Unknown("unread"),
                    (false, false) => match rules.choose(f) {
                        Choice::Rule(r) => Cover::Rule(r),
                        Choice::Default => Cover::Default,
                        Choice::Undecided => Cover::Unknown("undecided"),
                    },
                };
            }
        }
        let cache_differs = (covers.iter().zip(vias))
            .filter(|(c, v)| saved_differs(v, **c, &doc.rules.rules))
            .count();
        ViaMasks {
            covers,
            board,
            cache_differs,
        }
    }

    /// The mask settings via `i` of `doc` (`v`), spanning `start` to
    /// `end`, takes on the board; what it cannot take is reported.
    pub(super) fn attributes(
        &self,
        doc: &PcbDoc,
        i: usize,
        v: &apcb::Via,
        (start, end): (Layer, Layer),
        report: &mut Report,
    ) -> ViaAttributes {
        let cover = self.covers.get(i).copied().unwrap_or(Cover::Own);
        let mut decided = decide(v, cover, &doc.rules.rules);
        // A side the via does not reach has no opening (blind, buried).
        let reaches = |side: Layer| start == side || end == side;
        decided.tented[0] |= !reaches(Layer::TOP);
        decided.tented[1] |= !reaches(Layer::BOTTOM);
        report_via(doc, i, v, cover, &decided.unknown, report);
        let side = |k: usize| ViaMaskSide {
            expansion: expansion(decided.mils[k], decided.own, self.board),
            tented: decided.tented[k],
        };
        ViaAttributes {
            top: side(0),
            bottom: side(1),
            from_hole_edge: decided.from_hole_edge,
            ..ViaAttributes::default()
        }
    }

    /// Report once the vias that follow the rules on a board whose rules
    /// do not read whole: each keeps its own bits and saved values. Said
    /// with a count, as the pads' `pcb.rule_tenting_unused` is, since the
    /// rules cut off are not seen.
    pub(super) fn report(&self, report: &mut Report) {
        if self.cache_differs > 0 {
            let count = self.cache_differs;
            report.warn_detail(
                "pcb.via_mask_cache_differs",
                format!(
                    "{count} via(s) follow the solder mask rules but saved a different expansion; the rules' value is used"
                ),
                serde_json::json!({ "count": count }),
            );
        }
        let count = (self.covers.iter())
            .filter(|c| **c == Cover::Unknown("unread"))
            .count();
        if count == 0 {
            return;
        }
        report.warn_detail(
            "pcb.via_mask_rule_unknown",
            format!(
                "{count} via(s) follow the solder mask rules, but the rules do not read whole; each keeps its own tenting and saved expansions, which may not be its rule's"
            ),
            serde_json::json!({ "why": "unread", "count": count }),
        );
    }
}

/// A via's mask as the source has it, top side then bottom.
#[derive(Debug, Clone, PartialEq)]
struct Decided {
    tented: [bool; 2],
    /// Each side's expansion in mils; `None` is the board's value.
    mils: [Option<f64>; 2],
    from_hole_edge: bool,
    /// The values are the via's own settings, not the rules'.
    own: bool,
    /// What of the via's rule is not known, each said apart:
    /// `undecided`, `value_unread`, `bottom_unread`, `tenting_unread`.
    unknown: Vec<&'static str>,
}

/// The mask via `v` has under `cover`, with `rules` the board's rules.
/// A via in a mode byte no file shows (above 2) follows the rules with no
/// saved values.
fn decide(v: &apcb::Via, cover: Cover, rules: &[Rule]) -> Decided {
    let m = v.mask;
    let bits = [v.common.tent_top, v.common.tent_bottom];
    let stored = [m.top, m.bottom_mils()];
    let saved = if m.mode <= 1 { stored } else { [None, None] };
    let kept = |unknown: Vec<&'static str>| Decided {
        tented: bits,
        mils: saved,
        from_hole_edge: false,
        own: false,
        unknown,
    };
    match cover {
        Cover::Own => Decided {
            mils: stored,
            from_hole_edge: m.from_hole_edge,
            own: true,
            ..kept(Vec::new())
        },
        Cover::Rule(r) => {
            let rule = &rules[r];
            let tenting = rule.tenting();
            let top = rule.expansion_mils();
            // A separate bottom value that does not read keeps the saved
            // one, as an unreadable value does.
            let bottom_unread = rule.bottom_expansion_unread();
            let bottom = if bottom_unread {
                saved[1].or(top)
            } else {
                rule.bottom_expansion_mils().or(top).or(saved[1])
            };
            let unknown = [
                (top.is_none(), "value_unread"),
                (bottom_unread, "bottom_unread"),
                (!rule.tenting_unread().is_empty(), "tenting_unread"),
            ];
            Decided {
                tented: [0, 1].map(|k| tenting[k].unwrap_or(bits[k])),
                mils: [top.or(saved[0]), bottom],
                ..kept(unknown.into_iter().filter(|u| u.0).map(|u| u.1).collect())
            }
        }
        // A via no rule covers takes the 4 mil default on both sides, its
        // saved values being only a cache (#196). The "tenting follows
        // rule" byte opens it; at 0 its own bits decide.
        Cover::Default => Decided {
            tented: if m.follows_rule { [false, false] } else { bits },
            mils: [Some(default_mils(MaskKind::Solder)); 2],
            ..kept(Vec::new())
        },
        // Rules that do not read whole are said once for all vias.
        Cover::Unknown("unread") => kept(Vec::new()),
        Cover::Unknown(why) => kept(vec![why]),
    }
}

/// Whether via `v`, which follows the rules under `cover`, saved on a side
/// another expansion than the one it takes there: its rule's, or the
/// 4 mil default where no rule covers it (#197). The saved values are only
/// a cache. A via on its own settings, one whose rule is not known, one in
/// a mode byte no file shows, and a side with no saved value are not
/// compared; a side that keeps its saved value (its rule's does not read)
/// is the same.
fn saved_differs(v: &apcb::Via, cover: Cover, rules: &[Rule]) -> bool {
    if !matches!(cover, Cover::Rule(_) | Cover::Default) || v.mask.mode > 1 {
        return false;
    }
    let saved = [v.mask.top, v.mask.bottom_mils()];
    let taken = decide(v, cover, rules).mils;
    let length = |mils: f64| MaskValue::Length { mm: mm(mils) };
    (saved.into_iter().zip(taken)).any(|side| match side {
        (Some(s), Some(t)) => !same(length(s), length(t)),
        _ => false,
    })
}

/// A side's expansion of `mils` (`None`: the board's rule). A value the
/// rules give that equals the board's `board` stays on the rule; the
/// via's `own` values are always its own.
fn expansion(mils: Option<f64>, own: bool, board: MaskValue) -> MaskExpansion {
    let Some(mils) = mils else {
        return MaskExpansion::Rule;
    };
    let value = mm(mils);
    if !own && same(MaskValue::Length { mm: value }, board) {
        MaskExpansion::Rule
    } else {
        MaskExpansion::Manual { mm: value }
    }
}

/// Report what via `i` (`v`) of `doc` cannot take: a mask mode byte no
/// file shows, a hole-edge flag dropped because the via follows the
/// rules, and each part of its rule that is not known (`unknown`).
fn report_via(
    doc: &PcbDoc,
    i: usize,
    v: &apcb::Via,
    cover: Cover,
    unknown: &[&'static str],
    report: &mut Report,
) {
    let at = [v.position.x, v.position.y];
    let which = format!("via {} at ({}, {}) mil", i + 1, at[0], at[1]);
    if v.mask.mode > 2 {
        report.warn_detail(
            "pcb.via_mask_mode_unknown",
            format!(
                "{which} has mask mode byte {}, which no file read so far shows; read as following the rules, with no saved expansion",
                v.mask.mode
            ),
            serde_json::json!({ "via": i + 1, "at_mil": at, "byte": v.mask.mode }),
        );
    }
    if v.mask.from_hole_edge && cover != Cover::Own {
        report.warn_detail(
            "pcb.via_mask_from_hole_dropped",
            format!(
                "{which} measures its solder mask from its hole edge, but follows the rules; the flag is not carried, so its openings grow from its copper"
            ),
            serde_json::json!({ "via": i + 1, "at_mil": at }),
        );
    }
    let rule = match cover {
        Cover::Rule(r) => Some(&doc.rules.rules[r]),
        _ => None,
    };
    let name = rule.map(|r| r.params.string("NAME")).unwrap_or_default();
    for &why in unknown {
        let message = match why {
            "value_unread" => format!(
                "{which} is covered by the solder mask rule {name:?}, whose expansion does not read; it takes the rule's tenting and keeps its saved expansions"
            ),
            "bottom_unread" => format!(
                "{which} is covered by the solder mask rule {name:?}, whose separate bottom expansion does not read; its bottom keeps its saved expansion"
            ),
            "tenting_unread" => format!(
                "{which} is covered by the solder mask rule {name:?}, whose tenting field {} does not read as true or false; it keeps its own tenting on the sides that field would set",
                rule.map(|r| r.tenting_unread().join(", "))
                    .unwrap_or_default()
            ),
            _ => format!(
                "{which} follows the solder mask rules, but which rule covers it is not known (a rule tried before is skipped); it keeps its own tenting and saved expansions, which may not be its rule's"
            ),
        };
        report.warn_detail(
            "pcb.via_mask_rule_unknown",
            message,
            serde_json::json!({ "via": i + 1, "at_mil": at, "why": why, "rule": name }),
        );
    }
}

#[cfg(test)]
#[path = "via_mask_tests.rs"]
mod tests;

//! A board's design rules (`Rules6/Data`): per rule a `u16` number, then
//! its text parameters as a length-prefixed block. Layout and what is
//! proven: `docs/FORMAT_NOTES.md`, "Design rules".

use crate::bin::Reader;
use crate::error::{Error, Result};
use crate::params::Params;

/// `RULEKIND` of the solder mask expansion rule.
pub const SOLDER_MASK_EXPANSION: &str = "SolderMaskExpansion";

/// `RULEKIND` of the paste expansion rule.
pub const PASTE_MASK_EXPANSION: &str = "PasteMaskExpansion";

/// `RULEKIND` of the matched-length rule (#107).
pub const MATCHED_LENGTHS: &str = "MatchedLengths";

/// One design rule as stored.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Rule {
    /// The number before the parameters. It differs by kind (13 for the
    /// solder mask rule, 14 for the paste rule in the sample) but is not
    /// proven to name it, so the kind is read from `RULEKIND`.
    pub number: u16,
    pub params: Params,
}

impl Rule {
    /// Whether the rule is of `kind`, compared trimmed and case-folded.
    pub fn is_kind(&self, kind: &str) -> bool {
        let rule_kind = self.params.str("RULEKIND");
        rule_kind.trim().eq_ignore_ascii_case(kind)
    }

    /// `ENABLED` as the rules read it: `TRUE`, `T`, `1` or `YES`, and
    /// `FALSE`, `F`, `0` or `NO`, any case; `None` when missing or another
    /// text (such a rule is left out, said where it matters).
    pub fn enabled_value(&self) -> Option<bool> {
        let text = self.params.get("ENABLED")?.trim().to_ascii_uppercase();
        match text.as_str() {
            "TRUE" | "T" | "1" | "YES" => Some(true),
            "FALSE" | "F" | "0" | "NO" => Some(false),
            _ => None,
        }
    }

    pub fn enabled(&self) -> bool {
        self.enabled_value() == Some(true)
    }

    /// `PRIORITY` as the rules read it: the integer part of the number in
    /// its text, 1 the highest; `None` when missing, not a number, or
    /// below 1.
    pub fn priority_value(&self) -> Option<i64> {
        let value: f64 = self.params.get("PRIORITY")?.trim().parse().ok()?;
        let whole = value.trunc();
        (whole >= 1.0 && whole <= i64::MAX as f64).then_some(whole as i64)
    }

    /// [`Rule::priority_value`]; a rule with none comes last.
    pub fn priority(&self) -> i64 {
        self.priority_value().unwrap_or(i64::MAX)
    }

    /// Whether a one-object rule (the solder mask and paste expansion
    /// kinds, the only ones read) covers the whole board: its first scope
    /// is `All`. Only the first scope decides what such a rule covers;
    /// the second is ignored. A two-object rule would need both.
    pub fn is_board_wide(&self) -> bool {
        self.params
            .str("SCOPE1EXPRESSION")
            .trim()
            .eq_ignore_ascii_case("All")
    }

    /// `EXPANSION` of a mask or paste expansion rule, in mils.
    pub fn expansion_mils(&self) -> Option<f64> {
        self.params.pcb_mils("EXPANSION").filter(|v| v.is_finite())
    }

    /// A solder mask rule that covers (tents) the objects in its scope on
    /// either face.
    pub fn tents(&self) -> bool {
        self.tenting().contains(&Some(true))
    }

    /// The tenting fields this rule's [`Rule::tenting`] reads whose value
    /// is neither empty nor a boolean (`T`, `TRUE`, `1`, `F`, `FALSE`,
    /// `0`); each reads as none saved.
    pub fn tenting_unread(&self) -> Vec<&'static str> {
        let mut keys = vec!["ISTENTINGTOP"];
        if self.separate_bottom() {
            keys.push("ISTENTINGBOTTOM");
        }
        keys.retain(|key| {
            let value = self.params.str(key).trim();
            !value.is_empty() && saved_bool(value).is_none()
        });
        keys
    }

    /// Whether a paste rule saved that its pads take paste (`USEPASTE`,
    /// #43): `Some(false)` gives them none; `None` when empty or not a
    /// boolean ([`Rule::paste_unread`]).
    pub fn uses_paste(&self) -> Option<bool> {
        saved_bool(self.params.str("USEPASTE").trim())
    }

    /// The percent a paste rule sizes its openings by (`PERCENT`, #43):
    /// the opening's area is the copper's times `1 + p / 100`. A number,
    /// with or without a trailing `%`; `None` when empty or unreadable
    /// ([`Rule::paste_unread`]), and the rule then sizes by `EXPANSION`.
    pub fn percent(&self) -> Option<f64> {
        let value = self.params.str("PERCENT").trim();
        let number = value.strip_suffix('%').unwrap_or(value).trim();
        number.parse::<f64>().ok().filter(|p| p.is_finite())
    }

    /// The paste fields [`Rule::uses_paste`] and [`Rule::percent`] read
    /// whose value is neither empty nor readable.
    pub fn paste_unread(&self) -> Vec<&'static str> {
        let mut keys = Vec::new();
        let set = |key: &str| !self.params.str(key).trim().is_empty();
        if set("USEPASTE") && self.uses_paste().is_none() {
            keys.push("USEPASTE");
        }
        if set("PERCENT") && self.percent().is_none() {
            keys.push("PERCENT");
        }
        keys
    }

    /// A solder mask rule's separate bottom value in mils (#44): its
    /// `EXPANSIONBOTTOM` when it keeps separate values; `None` when it does
    /// not or the value does not read.
    pub fn bottom_expansion_mils(&self) -> Option<f64> {
        self.separate_bottom()
            .then(|| self.params.pcb_mils("EXPANSIONBOTTOM"))
            .flatten()
            .filter(|v| v.is_finite())
    }

    /// Whether the rule keeps a separate bottom value that does not read
    /// (#169): [`Rule::bottom_expansion_mils`] is then `None` though the
    /// bottom does not copy the top.
    pub fn bottom_expansion_unread(&self) -> bool {
        self.separate_bottom() && self.bottom_expansion_mils().is_none()
    }

    /// Whether the rule keeps a separate bottom value: the bottom face
    /// copies the top otherwise.
    fn separate_bottom(&self) -> bool {
        self.params.bool("USESEPARATEEXPANSIONS")
            && !self.params.str("EXPANSIONBOTTOM").trim().is_empty()
    }

    /// The tenting a solder mask rule saved for the top and the bottom
    /// face, `None` for a face it saved none for (#41). The bottom face
    /// copies the top unless the rule keeps separate values
    /// (`USESEPARATEEXPANSIONS`) and has a bottom one (`EXPANSIONBOTTOM`
    /// not empty); then it is `ISTENTINGBOTTOM`. Layout:
    /// `docs/FORMAT_NOTES.md`, "Design rules".
    pub fn tenting(&self) -> [Option<bool>; 2] {
        let saved = |key: &str| saved_bool(self.params.str(key).trim());
        let top = saved("ISTENTINGTOP");
        let bottom = if self.separate_bottom() {
            saved("ISTENTINGBOTTOM")
        } else {
            top
        };
        [top, bottom]
    }
}

/// A saved boolean field's value: `None` when empty or not a boolean
/// ([`Rule::tenting_unread`] names the latter).
fn saved_bool(value: &str) -> Option<bool> {
    match value.to_ascii_uppercase().as_str() {
        "T" | "TRUE" | "1" => Some(true),
        "F" | "FALSE" | "0" => Some(false),
        _ => None,
    }
}

/// The rules of a board, and whether they do not read whole: the stream
/// ends in a record that does not read (the rules before it are kept), or
/// the stream itself does not read (none are).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Rules {
    pub rules: Vec<Rule>,
    pub unread: bool,
    /// Why they do not read whole, when they do not.
    pub error: Option<String>,
}

impl Rules {
    fn stop(&mut self, e: Error) {
        self.unread = true;
        self.error = Some(e.to_string());
    }
}

/// Read the `Rules6/Data` stream as the container gave it: a stream that
/// does not read leaves the board without rules, marked unread, rather
/// than failing the board (the rules are optional).
pub fn rules_read(read: Result<Option<Vec<u8>>>) -> Rules {
    match read {
        Ok(data) => rules(data.as_deref()),
        Err(e) => {
            let mut out = Rules::default();
            out.stop(e);
            out
        }
    }
}

/// Read `Rules6/Data`; no stream is no rules.
pub fn rules(data: Option<&[u8]>) -> Rules {
    let mut out = Rules::default();
    let Some(data) = data else {
        return out;
    };
    let mut r = Reader::new(data, "Rules6");
    while !r.is_empty() {
        let number = match r.u16("rule number") {
            Ok(n) => n,
            Err(e) => {
                out.stop(e);
                break;
            }
        };
        let block = match r.block("rule record") {
            Ok(b) => b,
            Err(e) => {
                out.stop(e);
                break;
            }
        };
        out.rules.push(Rule {
            number,
            params: Params::parse(block),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(number: u16, text: &str) -> Vec<u8> {
        let mut b = number.to_le_bytes().to_vec();
        let body = [text.as_bytes(), &[0]].concat();
        b.extend_from_slice(&(body.len() as u32).to_le_bytes());
        b.extend_from_slice(&body);
        b
    }

    /// #44: a solder mask rule's separate bottom value, only when it keeps
    /// separate values.
    #[test]
    fn a_mask_rule_reads_its_separate_bottom_value() {
        let rule = |text: &str| Rule {
            number: 13,
            params: Params::parse(text.as_bytes()),
        };
        let separate = rule("|EXPANSION=4mil|USESEPARATEEXPANSIONS=TRUE|EXPANSIONBOTTOM=2mil");
        assert_eq!(separate.bottom_expansion_mils(), Some(2.0));
        let off = rule("|EXPANSION=4mil|USESEPARATEEXPANSIONS=FALSE|EXPANSIONBOTTOM=2mil");
        assert_eq!(off.bottom_expansion_mils(), None);
        let empty = rule("|EXPANSION=4mil|USESEPARATEEXPANSIONS=TRUE|EXPANSIONBOTTOM=");
        assert_eq!(empty.bottom_expansion_mils(), None);
    }

    /// #43: a paste rule's USEPASTE and PERCENT; empty is none, a value
    /// that does not read is none and named.
    #[test]
    fn a_paste_rule_reads_its_paste_switch_and_percent() {
        let rule = |text: &str| Rule {
            number: 14,
            params: Params::parse(text.as_bytes()),
        };
        let plain = rule("|EXPANSION=0mil");
        assert_eq!((plain.uses_paste(), plain.percent()), (None, None));
        assert!(plain.paste_unread().is_empty());
        let off = rule("|USEPASTE=FALSE|PERCENT=-20");
        assert_eq!(
            (off.uses_paste(), off.percent()),
            (Some(false), Some(-20.0))
        );
        assert_eq!(rule("|PERCENT=15%").percent(), Some(15.0));
        let empty = rule("|USEPASTE=|PERCENT=");
        assert_eq!((empty.uses_paste(), empty.percent()), (None, None));
        assert!(empty.paste_unread().is_empty());
        let odd = rule("|USEPASTE=maybe|PERCENT=lots");
        assert_eq!((odd.uses_paste(), odd.percent()), (None, None));
        assert_eq!(odd.paste_unread(), ["USEPASTE", "PERCENT"]);
    }

    /// #41: a mask rule's tenting per face; the bottom copies the top
    /// unless the rule keeps a separate bottom value.
    #[test]
    fn a_mask_rule_tenting_is_read_per_face() {
        let tenting = |text: &str| {
            Rule {
                number: 13,
                params: Params::parse(text.as_bytes()),
            }
            .tenting()
        };
        assert_eq!(tenting("|EXPANSION=4mil"), [None, None]);
        assert_eq!(
            tenting("|ISTENTINGTOP=TRUE|ISTENTINGBOTTOM=FALSE"),
            [Some(true), Some(true)]
        );
        let separate = "|USESEPARATEEXPANSIONS=TRUE|EXPANSIONBOTTOM=2mil";
        assert_eq!(
            tenting(&format!(
                "{separate}|ISTENTINGTOP=TRUE|ISTENTINGBOTTOM=FALSE"
            )),
            [Some(true), Some(false)]
        );
        // A separate flag with no bottom value still copies the top.
        assert_eq!(
            tenting(
                "|USESEPARATEEXPANSIONS=TRUE|EXPANSIONBOTTOM=|ISTENTINGTOP=FALSE|ISTENTINGBOTTOM=TRUE"
            ),
            [Some(false), Some(false)]
        );
        assert_eq!(
            tenting(&format!("{separate}|ISTENTINGTOP=TRUE")),
            [Some(true), None]
        );
        // An empty or unreadable field saves none; the unreadable one is
        // named.
        let rule = |text: &str| Rule {
            number: 13,
            params: Params::parse(text.as_bytes()),
        };
        assert_eq!(tenting("|ISTENTINGTOP="), [None, None]);
        assert!(rule("|ISTENTINGTOP=").tenting_unread().is_empty());
        let odd = rule("|ISTENTINGTOP=maybe");
        assert_eq!(odd.tenting(), [None, None]);
        assert_eq!(odd.tenting_unread(), ["ISTENTINGTOP"]);
        // Only a face that tents makes the rule tent.
        assert!(!rule("|ISTENTINGTOP=FALSE|ISTENTINGBOTTOM=TRUE").tents());
        assert!(rule(&format!("{separate}|ISTENTINGTOP=F|ISTENTINGBOTTOM=T")).tents());
    }

    #[test]
    fn a_mask_rule_reads_its_kind_scope_and_expansion() {
        let data = [
            record(
                13,
                "|RULEKIND=SolderMaskExpansion|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All\
                 |ENABLED=TRUE|PRIORITY=1|EXPANSION=4mil|ISTENTINGTOP=FALSE",
            ),
            record(
                14,
                "|RULEKIND=PasteMaskExpansion|SCOPE1EXPRESSION=IsPad|SCOPE2EXPRESSION=All\
                 |ENABLED=FALSE|PRIORITY=2|EXPANSION=-0.1mm",
            ),
        ]
        .concat();
        let read = rules(Some(&data));
        assert!(!read.unread);
        let [mask, paste] = read.rules.as_slice() else {
            panic!("{read:?}")
        };
        assert_eq!(mask.number, 13);
        assert!(mask.is_kind(SOLDER_MASK_EXPANSION) && !mask.is_kind(PASTE_MASK_EXPANSION));
        assert!(mask.enabled() && mask.is_board_wide() && !mask.tents());
        assert_eq!(mask.priority(), 1);
        assert_eq!(mask.expansion_mils(), Some(4.0));
        assert!(paste.is_kind(PASTE_MASK_EXPANSION));
        assert!(!paste.enabled() && !paste.is_board_wide());
        let mils = paste.expansion_mils().unwrap();
        assert!((mils + 0.1 / 0.0254).abs() < 1e-9, "{mils}");
    }

    #[test]
    fn a_record_cut_short_keeps_the_rules_before_it() {
        let mut data = record(13, "|RULEKIND=SolderMaskExpansion|EXPANSION=4mil");
        let whole = data.len();
        data.extend(record(14, "|RULEKIND=PasteMaskExpansion"));
        data.truncate(whole + 8);
        let read = rules(Some(&data));
        assert!(read.unread);
        assert_eq!(read.rules.len(), 1);
        assert!(read.error.is_some_and(|e| e.contains("Rules6")));
        assert!(rules(None).rules.is_empty() && !rules(None).unread);
    }

    /// A mask or paste rule covers one object: its second scope does not
    /// narrow it.
    #[test]
    fn a_rule_whose_first_scope_is_all_is_board_wide() {
        let wide = |scopes: &str| {
            Rule {
                number: 0,
                params: Params::parse(format!("|RULEKIND=SolderMaskExpansion{scopes}").as_bytes()),
            }
            .is_board_wide()
        };
        assert!(wide("|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=IsPad"));
        assert!(wide("|SCOPE1EXPRESSION= all |SCOPE2EXPRESSION=All"));
        assert!(!wide("|SCOPE1EXPRESSION=IsPad|SCOPE2EXPRESSION=All"));
        assert!(!wide("|SCOPE2EXPRESSION=All"));
    }

    /// A container fault on the stream marks the rules unread with the
    /// fault's text; it does not fail the board.
    #[test]
    fn a_stream_that_does_not_read_is_no_rules_marked_unread() {
        let read = rules_read(Err(Error::Malformed("bad sector chain".into())));
        assert!(read.unread && read.rules.is_empty());
        assert_eq!(read.error.as_deref(), Some("bad sector chain"));
        assert_eq!(rules_read(Ok(None)), Rules::default());
    }
}

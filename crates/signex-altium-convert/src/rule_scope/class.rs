//! The board's net, component and pad classes as the scopes ask them
//! (#55): which classes hold each pad's net, component and pad. Mapping:
//! `docs/FORMAT_NOTES.md`, "Classes".

use std::collections::HashMap;

use altium_format::pcb::{self as apcb, PcbDoc};
use altium_format::pcb_classes::{COMPONENT_CLASS, Classes, NET_CLASS, PAD_CLASS};

use super::eval::{ClassFact, ClassKind, Owner, PadFacts};
use crate::report::Report;

/// The predicate kind a class kind code is read for; `None` for the other
/// codes, which are kept by number and not used.
fn kind_of(code: i64) -> Option<ClassKind> {
    match code {
        NET_CLASS => Some(ClassKind::Net),
        COMPONENT_CLASS => Some(ClassKind::Component),
        PAD_CLASS => Some(ClassKind::Pad),
        _ => None,
    }
}

/// A class with a blank name, which is left out.
fn unnamed(name: &str) -> bool {
    name.trim().is_empty()
}

/// The board's classes by kind, their names and members folded.
pub(super) struct ClassMaps {
    /// Per kind, the built-in classes that hold every object of it.
    supers: [Vec<String>; 3],
    /// Per kind, each member's classes.
    members: [HashMap<String, Vec<String>>; 3],
    /// The component classes whose members the file does not store (no
    /// members and not built-in: the side and board-outline classes the
    /// original tool computes). Our reading, `docs/FORMAT_NOTES.md`.
    computed: Vec<String>,
}

impl ClassMaps {
    /// The maps of `classes`; `None` when the stream does not read.
    pub(super) fn of(classes: &Classes) -> Option<Self> {
        if classes.unread {
            return None;
        }
        let mut maps = ClassMaps {
            supers: Default::default(),
            members: Default::default(),
            computed: Vec::new(),
        };
        for c in &classes.classes {
            let Some(kind) = kind_of(c.kind) else {
                continue;
            };
            if unnamed(&c.name) {
                continue;
            }
            let (k, name) = (kind as usize, c.name.to_ascii_lowercase());
            if c.superclass {
                maps.supers[k].push(name);
            } else if kind == ClassKind::Component && c.members.is_empty() {
                maps.computed.push(name);
            } else {
                for m in &c.members {
                    let held = maps.members[k].entry(m.to_ascii_lowercase()).or_default();
                    held.push(name.clone());
                }
            }
        }
        Some(maps)
    }

    /// The classes of `kind` holding the object named `key`.
    fn holding(&self, kind: ClassKind, key: &str) -> ClassFact {
        let k = kind as usize;
        let mut holding = self.supers[k].clone();
        if let Some(names) = self.members[k].get(&key.to_ascii_lowercase()) {
            holding.extend(names.iter().cloned());
        }
        let unknown = match kind {
            ClassKind::Component => self.computed.clone(),
            _ => Vec::new(),
        };
        ClassFact { holding, unknown }
    }

    /// The class facts of pad `p` of `doc`, whose other facts are `f`: its
    /// net's (none for no net or a blank name), its component's by
    /// designator (none for a free pad; not known for a blank designator),
    /// and its own as `<designator>-<pad>` (not known for a free pad or a
    /// blank designator). A pad naming a net or component the board does
    /// not list knows none of the three.
    pub(super) fn facts(
        &self,
        doc: &PcbDoc,
        p: &apcb::Pad,
        f: &PadFacts,
    ) -> [Option<ClassFact>; 3] {
        self.object_facts(doc, p.common.net, &p.name, f)
    }

    /// The class facts of an object on net `net` named `name` (a pad's
    /// name; a via has none, and is in no pad class, #169), as
    /// [`ClassMaps::facts`] reads them.
    pub(super) fn object_facts(
        &self,
        doc: &PcbDoc,
        net: Option<u16>,
        name: &str,
        f: &PadFacts,
    ) -> [Option<ClassFact>; 3] {
        let net_name = net.map(|n| doc.nets.get(usize::from(n)));
        // A net or component the board does not list: no class fact is
        // known.
        if matches!(net_name, Some(None)) || f.owner == Owner::Unknown {
            return [None, None, None];
        }
        let net = match net_name.flatten() {
            None => Some(ClassFact::default()),
            Some(name) if name.trim().is_empty() => Some(ClassFact::default()),
            Some(name) => Some(self.holding(ClassKind::Net, name)),
        };
        let designator = match &f.owner {
            Owner::Placed(Some(d), _) => Some(d.as_str()),
            _ => None,
        };
        let component = match &f.owner {
            Owner::Free => Some(ClassFact::default()),
            _ => designator.map(|d| self.holding(ClassKind::Component, d)),
        };
        let pad = designator.map(|d| self.holding(ClassKind::Pad, &format!("{d}-{name}")));
        [net, component, pad]
    }
}

/// Report a class stream that does not read (every class fact is then not
/// known, so class-scoped rules skip), and the net, component and pad
/// classes with a blank name, which are left out; once each.
pub(super) fn report_classes(classes: &Classes, report: &mut Report) {
    if classes.unread {
        report.warn_detail(
            "pcb.classes_unread",
            "the board's classes do not read whole; a rule scoped by a class is skipped where it is reached",
            serde_json::json!({ "error": classes.error }),
        );
    }
    // Only the kinds the scopes read: the others are not used.
    let read = |c: &&altium_format::pcb_classes::Class| kind_of(c.kind).is_some();
    let count = (classes.classes.iter().filter(read))
        .filter(|c| unnamed(&c.name))
        .count();
    if count > 0 {
        report.warn_detail(
            "pcb.class_unnamed",
            format!("{count} net, component or pad class(es) with a blank name are left out"),
            serde_json::json!({ "count": count }),
        );
    }
}

#[cfg(test)]
mod tests {
    use altium_format::Params;
    use altium_format::pcb::Layer;
    use altium_format::pcb_classes::Class;

    use super::super::board_facts;
    use super::super::eval::{Truth, compile};
    use super::super::parse::parse;
    use super::*;
    use crate::pcb::tests::one_pad_board;

    fn class(name: &str, kind: i64, members: &[&str], superclass: bool) -> Class {
        Class {
            name: name.into(),
            kind,
            members: members.iter().map(|m| m.to_string()).collect(),
            superclass,
        }
    }

    /// The one pad's board: pad "1" of component U1 on net GND, with a
    /// class of each kind holding it, the built-in classes, a computed
    /// component class and classes with a blank name.
    fn board() -> PcbDoc {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        doc.nets = vec!["GND".into()];
        doc.primitives.pads[0].common.net = Some(0);
        doc.components[0].params = Params::parse(b"|SOURCEDESIGNATOR=U1|");
        doc.classes.classes = vec![
            class("Power", NET_CLASS, &["VCC", "gnd"], false),
            class("All Nets", NET_CLASS, &[], true),
            class("ICs", COMPONENT_CLASS, &["u1"], false),
            class("All Components", COMPONENT_CLASS, &[], true),
            class("Top Side Components", COMPONENT_CLASS, &[], false),
            class("Wide", PAD_CLASS, &["U1-1"], false),
            class("All Pads", PAD_CLASS, &[], true),
            class("", PAD_CLASS, &["U1-1"], false),
            // Not a class of these predicates: kept by number, not used.
            class("Layers", 2, &["GND"], false),
            // Blank, but of a kind not read: not counted as unnamed.
            class(" ", 2, &[], false),
        ];
        doc
    }

    fn holds(doc: &PcbDoc, text: &str) -> Truth {
        let facts = board_facts(doc);
        let f = &facts[0];
        let scope = compile(&parse(text).expect("parses")).expect("in the subset");
        scope.holds(f)
    }

    #[test]
    fn each_kind_of_class_holds_the_pad_by_folded_name() {
        let doc = board();
        for text in [
            "InNetClass('power')",
            "InNetClass('All Nets')",
            "InComponentClass('ics')",
            "InComponentClass('All Components')",
            "InPadClass('WIDE')",
            "InPadClass('All Pads')",
        ] {
            assert_eq!(holds(&doc, text), Ok(true), "{text}");
        }
        // A class the board does not have, or of another kind: false.
        let other_kind = ["InNetClass('Layers')", "InPadClass('Power')"];
        for text in ["InNetClass('Nope')"].into_iter().chain(other_kind) {
            assert_eq!(holds(&doc, text), Ok(false), "{text}");
        }
        // A computed class's members are not known: a skip.
        assert!(holds(&doc, "InComponentClass('Top Side Components')").is_err());
        // So these decide now, where #50 skipped them.
        assert_eq!(holds(&doc, "not InNetClass('X')"), Ok(true));
        assert_eq!(holds(&doc, "InNetClass('X') or IsPad"), Ok(true));
    }

    /// A free pad on no net is in no net or component class; its pad
    /// classes are not known. A blank designator leaves the component and
    /// pad classes not known; a net the board does not list, the net
    /// classes.
    #[test]
    fn facts_a_pad_cannot_answer_skip() {
        let mut doc = board();
        let p = &mut doc.primitives.pads[0];
        (p.common.component, p.common.net) = (None, None);
        assert_eq!(holds(&doc, "InNetClass('All Nets')"), Ok(false));
        assert_eq!(holds(&doc, "InComponentClass('All Components')"), Ok(false));
        assert!(holds(&doc, "InPadClass('All Pads')").is_err());

        let mut doc = board();
        doc.components[0].params = Params::default();
        assert!(holds(&doc, "InComponentClass('ICs')").is_err());
        assert!(holds(&doc, "InPadClass('Wide')").is_err());
        assert_eq!(holds(&doc, "InNetClass('Power')"), Ok(true));

        // A net or component the board does not list: every class fact
        // is unknown, the listed one's too.
        let mut doc = board();
        doc.primitives.pads[0].common.net = Some(7);
        assert!(holds(&doc, "InNetClass('All Nets')").is_err());
        assert!(holds(&doc, "InComponentClass('ICs')").is_err());
        assert!(holds(&doc, "InPadClass('Wide')").is_err());
        let mut doc = board();
        doc.primitives.pads[0].common.component = Some(9);
        assert!(holds(&doc, "InNetClass('Power')").is_err());
    }

    /// A class stream that does not read leaves every class fact not
    /// known; it and the class with no name are said once each.
    #[test]
    fn unread_and_unnamed_classes_are_reported() {
        let mut report = Report::default();
        report_classes(&board().classes, &mut report);
        let codes: Vec<&str> = report.items().iter().map(|i| i.code).collect();
        assert_eq!(codes, ["pcb.class_unnamed"]);
        // The pad class only; the blank class of kind 2 is not read.
        assert_eq!(report.items()[0].detail["count"], 1);

        let mut doc = board();
        doc.classes.unread = true;
        assert!(holds(&doc, "InNetClass('Power')").is_err());
        let mut report = Report::default();
        report_classes(&doc.classes, &mut report);
        let codes: Vec<&str> = report.items().iter().map(|i| i.code).collect();
        assert!(codes.contains(&"pcb.classes_unread"), "{codes:?}");
    }
}

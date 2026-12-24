//! Component implementations to footprint bindings: the current PCB model
//! is the default footprint, the other PCB models are alternates in list
//! order, and a pin map that is not 1:1 becomes pin map overrides.

use std::collections::{HashMap, HashSet};

use altium_format::sch::{Component, Implementation};
use serde_json::json;
use signex_library::PrimitiveRef;
use signex_library::component::PinPadOverride;
use signex_library::footprint_binding::FootprintBinding;
use uuid::Uuid;

use crate::report::Report;

/// Footprints by name, case-insensitive, first one wins. A footprint that
/// was refused (not written) keeps its place: a part naming it is told so,
/// and never takes another library's footprint of the same name.
#[derive(Default)]
pub struct FootprintIndex {
    /// `None` for a refused footprint.
    by_name: HashMap<String, (Option<Uuid>, String)>,
    /// By (library source name, footprint name), both lower case.
    by_pair: HashMap<(String, String), Option<Uuid>>,
}

/// What a model name finds.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Found {
    Written(Uuid),
    Refused,
    Missing,
}

impl FootprintIndex {
    /// Add a footprint defined at `source` (`<library>:<name>`); when the
    /// name is taken, the source of the first definition.
    pub fn insert(&mut self, name: &str, id: Uuid, source: &str) -> Result<(), String> {
        self.put(name, Some(id), source)
    }

    /// Add a footprint that was refused, as [`FootprintIndex::insert_in`]
    /// and [`FootprintIndex::insert`] add a written one; when the name is
    /// taken (by any earlier footprint, written or not, this library's
    /// included), the source of the first definition, which parts bind to.
    pub fn insert_refused(
        &mut self,
        library: &str,
        name: &str,
        source: &str,
    ) -> Result<(), String> {
        self.by_pair
            .entry((library.to_lowercase(), name.trim().to_lowercase()))
            .or_insert(None);
        self.put(name, None, source)
    }

    /// Whether the first footprint of `name` was refused (not written).
    pub fn first_refused(&self, name: &str) -> bool {
        self.by_name
            .get(&name.trim().to_lowercase())
            .is_some_and(|(id, _)| id.is_none())
    }

    fn put(&mut self, name: &str, id: Option<Uuid>, source: &str) -> Result<(), String> {
        let key = name.trim().to_lowercase();
        if let Some((_, first)) = self.by_name.get(&key) {
            return Err(first.clone());
        }
        self.by_name.insert(key, (id, source.to_string()));
        Ok(())
    }

    /// Record where a footprint lives, for rows that name its library.
    pub fn insert_in(&mut self, library: &str, name: &str, id: Uuid) {
        self.by_pair
            .entry((library.to_lowercase(), name.trim().to_lowercase()))
            .or_insert(Some(id));
    }

    /// A model name of the form `<library>\u{1f}<name>` names its library.
    fn get(&self, name: &str) -> Found {
        let hit = if let Some((lib, n)) = name.split_once('\u{1f}') {
            self.by_pair
                .get(&(lib.to_lowercase(), n.trim().to_lowercase()))
                .copied()
        } else {
            self.by_name
                .get(&name.trim().to_lowercase())
                .map(|(id, _)| *id)
        };
        match hit {
            Some(Some(id)) => Found::Written(id),
            Some(None) => Found::Refused,
            None => Found::Missing,
        }
    }
}

/// A model name as the report shows it: `<library>:<name>` for one that
/// names its library.
fn shown(model_name: &str) -> String {
    model_name.replace('\u{1f}', ":")
}

/// What a component binds.
#[derive(Debug, Default, PartialEq)]
pub struct Binding {
    pub default: Option<Uuid>,
    /// Pin map of the default footprint (row column `pin_map_overrides`).
    pub default_overrides: Vec<PinPadOverride>,
    pub alternates: Vec<(Uuid, Vec<PinPadOverride>)>,
}

impl Binding {
    /// The alternates as row bindings, each pinned to its footprint's
    /// version (`versions`, by footprint id).
    pub fn alternate_bindings(
        &self,
        library: Uuid,
        versions: &HashMap<Uuid, String>,
    ) -> Vec<FootprintBinding> {
        self.alternates
            .iter()
            .map(|(id, map)| FootprintBinding {
                footprint: PrimitiveRef::new(library, *id),
                version: versions.get(id).cloned().unwrap_or_default(),
                pin_map_overrides: map.clone(),
            })
            .collect()
    }
}

fn overrides(i: &Implementation) -> Vec<PinPadOverride> {
    i.pin_map
        .iter()
        .filter(|(pin, pad)| pin != pad)
        .map(|(pin, pad)| PinPadOverride::new(pin.clone(), pad.clone()))
        .collect()
}

/// Bind `comp`'s PCB models. `None` means the part must be skipped; the
/// error item is already in `report`.
pub fn bind(comp: &Component, index: &FootprintIndex, report: &mut Report) -> Option<Binding> {
    let mut pcb: Vec<&Implementation> = Vec::new();
    for i in &comp.implementations {
        if i.model_type.eq_ignore_ascii_case("PCBLIB") {
            if !i.model_name.trim().is_empty() {
                pcb.push(i);
            }
        } else if !i.model_type.is_empty() || !i.model_name.is_empty() {
            report.warn_detail(
                "part.model_skipped",
                format!("{} model {:?} not imported", i.model_type, i.model_name),
                json!({ "model_type": i.model_type, "model_name": i.model_name }),
            );
        }
    }
    if pcb.is_empty() {
        return Some(Binding::default());
    }
    if let Some(i) = pcb.iter().find(|i| i.pin_map_unread) {
        report.warn_detail(
            "part.pin_map_unread",
            format!(
                "footprint {} has a pin map this reader cannot decode; part skipped rather than bound 1:1",
                i.model_name
            ),
            json!({ "footprint": i.model_name }),
        );
        return None;
    }
    let current = pcb.iter().position(|i| i.is_current);
    if current.is_none() && pcb.len() > 1 {
        report.warn(
            "part.footprint_no_current",
            "no footprint is marked current; the first is the default",
        );
    }
    let default_at = current.unwrap_or(0);
    let order = std::iter::once(default_at).chain((0..pcb.len()).filter(|k| *k != default_at));

    let mut out = Binding::default();
    let mut seen = HashSet::new();
    for k in order {
        let i = pcb[k];
        let id = match index.get(&i.model_name) {
            Found::Written(id) => id,
            Found::Refused => {
                report.warn_detail(
                    "part.footprint_not_written",
                    format!(
                        "footprint {} was not written (see its footprint.not_written item); part skipped",
                        shown(&i.model_name)
                    ),
                    json!({ "footprint": shown(&i.model_name) }),
                );
                return None;
            }
            Found::Missing => {
                report.warn_detail(
                    "part.footprint_missing",
                    format!(
                        "footprint {} not found in the given libraries; part skipped",
                        i.model_name
                    ),
                    json!({ "footprint": i.model_name }),
                );
                return None;
            }
        };
        if !seen.insert(id) {
            report.warn_detail(
                "part.model_skipped",
                format!(
                    "footprint {:?} is bound twice; the repeat is not imported",
                    i.model_name
                ),
                json!({ "model_type": i.model_type, "model_name": i.model_name }),
            );
            continue;
        }
        if out.default.is_none() {
            out.default = Some(id);
            out.default_overrides = overrides(i);
        } else {
            out.alternates.push((id, overrides(i)));
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn imp(name: &str, current: bool, map: &[(&str, &str)]) -> Implementation {
        Implementation {
            model_name: name.into(),
            model_type: "PCBLIB".into(),
            is_current: current,
            pin_map: map
                .iter()
                .map(|(a, b)| ((*a).into(), (*b).into()))
                .collect(),
            pin_map_unread: false,
        }
    }

    fn index() -> (FootprintIndex, [Uuid; 3]) {
        let ids = [Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3)];
        let mut ix = FootprintIndex::default();
        for (n, id) in ["A", "B", "C"].iter().zip(ids) {
            assert!(ix.insert(n, id, n).is_ok());
        }
        (ix, ids)
    }

    fn comp(list: Vec<Implementation>) -> Component {
        Component {
            implementations: list,
            ..Default::default()
        }
    }

    #[test]
    fn a_refused_footprint_keeps_its_name_from_a_later_library() {
        let mut ix = FootprintIndex::default();
        assert!(ix.insert_refused("First", "SO-8", "First:SO-8").is_ok());
        // The same name, written from a later library.
        assert!(
            ix.insert("SO-8", Uuid::from_u128(9), "Second:SO-8")
                .is_err()
        );
        ix.insert_in("Second", "SO-8", Uuid::from_u128(9));
        let mut r = Report::default();
        assert_eq!(bind(&comp(vec![imp("SO-8", true, &[])]), &ix, &mut r), None);
        assert_eq!(r.items()[0].code, "part.footprint_not_written");
        // A row naming the later library gets that one.
        let mut r = Report::default();
        let named = imp("Second\u{1f}SO-8", true, &[]);
        let b = bind(&comp(vec![named]), &ix, &mut r).unwrap();
        assert_eq!(b.default, Some(Uuid::from_u128(9)));
        let mut r = Report::default();
        let first = imp("First\u{1f}SO-8", true, &[]);
        assert_eq!(bind(&comp(vec![first]), &ix, &mut r), None);
        assert!(r.items()[0].message.contains("First:SO-8"));
    }

    #[test]
    fn a_refused_namesake_after_a_written_footprint_is_a_collision() {
        let mut ix = FootprintIndex::default();
        assert!(ix.insert("SO-8", Uuid::from_u128(1), "First:SO-8").is_ok());
        ix.insert_in("First", "SO-8", Uuid::from_u128(1));
        // The later, refused namesake: the caller reports the collision.
        assert_eq!(
            ix.insert_refused("Second", "SO-8", "Second:SO-8"),
            Err("First:SO-8".to_string())
        );
        // A bare name binds the first, as the collision item says.
        let mut r = Report::default();
        let b = bind(&comp(vec![imp("SO-8", true, &[])]), &ix, &mut r).unwrap();
        assert_eq!(b.default, Some(Uuid::from_u128(1)));
        // The later library's own name tells its part it was not written.
        let mut r = Report::default();
        let named = imp("Second\u{1f}SO-8", true, &[]);
        assert_eq!(bind(&comp(vec![named]), &ix, &mut r), None);
        assert_eq!(r.items()[0].code, "part.footprint_not_written");
    }

    #[test]
    fn two_footprints_of_one_name_in_one_library_are_a_collision() {
        let mut ix = FootprintIndex::default();
        assert!(ix.insert("SO-8", Uuid::from_u128(1), "Lib:SO-8").is_ok());
        ix.insert_in("Lib", "SO-8", Uuid::from_u128(1));
        assert_eq!(
            ix.insert_refused("Lib", "SO-8", "Lib:SO-8"),
            Err("Lib:SO-8".to_string())
        );
        // The qualified name keeps the first too, as the collision item says.
        let mut r = Report::default();
        let named = imp("Lib\u{1f}SO-8", true, &[]);
        let b = bind(&comp(vec![named]), &ix, &mut r).unwrap();
        assert_eq!(b.default, Some(Uuid::from_u128(1)));
    }

    #[test]
    fn no_implementation_means_no_footprint() {
        let (ix, _) = index();
        let mut r = Report::default();
        assert_eq!(bind(&comp(vec![]), &ix, &mut r), Some(Binding::default()));
        assert!(r.is_empty());
    }

    #[test]
    fn one_footprint_is_the_default() {
        let (ix, ids) = index();
        let mut r = Report::default();
        let b = bind(&comp(vec![imp("a", true, &[])]), &ix, &mut r).unwrap();
        assert_eq!(b.default, Some(ids[0]));
        assert!(b.alternates.is_empty() && b.default_overrides.is_empty());
    }

    #[test]
    fn the_current_model_is_the_default_and_the_rest_keep_list_order() {
        let (ix, ids) = index();
        let mut r = Report::default();
        let list = vec![
            imp("A", false, &[]),
            imp("B", true, &[]),
            imp("C", false, &[]),
        ];
        let b = bind(&comp(list), &ix, &mut r).unwrap();
        assert_eq!(b.default, Some(ids[1]));
        assert_eq!(
            b.alternates.iter().map(|a| a.0).collect::<Vec<_>>(),
            [ids[0], ids[2]]
        );
        assert!(r.is_empty());
    }

    #[test]
    fn without_a_current_flag_the_first_is_the_default() {
        let (ix, ids) = index();
        let mut r = Report::default();
        let b = bind(
            &comp(vec![imp("B", false, &[]), imp("C", false, &[])]),
            &ix,
            &mut r,
        )
        .unwrap();
        assert_eq!(b.default, Some(ids[1]));
        assert_eq!(r.items()[0].code, "part.footprint_no_current");
    }

    #[test]
    fn only_remapped_pins_become_overrides() {
        let (ix, ids) = index();
        let mut r = Report::default();
        let list = vec![
            imp("A", true, &[("1", "1"), ("2", "3")]),
            imp("B", false, &[("1", "2")]),
        ];
        let b = bind(&comp(list), &ix, &mut r).unwrap();
        assert_eq!(b.default_overrides, vec![PinPadOverride::new("2", "3")]);
        assert_eq!(
            b.alternates,
            vec![(ids[1], vec![PinPadOverride::new("1", "2")])]
        );
    }

    #[test]
    fn an_unread_pin_map_skips_the_part_instead_of_binding_1_to_1() {
        let (ix, _) = index();
        let mut r = Report::default();
        let mut i = imp("A", true, &[]);
        i.pin_map_unread = true;
        assert_eq!(bind(&comp(vec![i]), &ix, &mut r), None);
        assert_eq!(r.items()[0].code, "part.pin_map_unread");
        assert_eq!(r.items()[0].severity, crate::report::Severity::Error);
    }

    #[test]
    fn a_missing_footprint_skips_the_part() {
        let (ix, _) = index();
        let mut r = Report::default();
        let list = vec![imp("A", true, &[]), imp("Nope", false, &[])];
        assert_eq!(bind(&comp(list), &ix, &mut r), None);
        assert_eq!(r.items()[0].code, "part.footprint_missing");
        assert_eq!(r.items()[0].severity, crate::report::Severity::Error);
    }

    #[test]
    fn other_model_kinds_are_reported_as_info() {
        let (ix, ids) = index();
        let mut r = Report::default();
        let mut sim = imp("SPICE1", false, &[]);
        sim.model_type = "SIM".into();
        let b = bind(&comp(vec![sim, imp("A", true, &[])]), &ix, &mut r).unwrap();
        assert_eq!(b.default, Some(ids[0]));
        assert_eq!(r.items()[0].code, "part.model_skipped");
        assert_eq!(r.worst(), Some(crate::report::Severity::Info));
    }

    #[test]
    fn a_footprint_bound_twice_is_bound_once() {
        let (ix, ids) = index();
        let mut r = Report::default();
        let b = bind(
            &comp(vec![imp("A", true, &[]), imp("a", false, &[])]),
            &ix,
            &mut r,
        )
        .unwrap();
        assert_eq!(b.default, Some(ids[0]));
        assert!(b.alternates.is_empty());
        assert_eq!(r.items().len(), 1);
    }
}

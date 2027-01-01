//! Copper joining pads of different numbers, decided from the database rows
//! that use the footprint: written as a pad when every row lands the pads on
//! one pin, kept a blocking copper area otherwise.

use altium_format::Params;
use altium_format::pcb::{Common, Layer, PcbLib, Region};
use altium_format::sch::{Component, Pin, Pt, SchLib};
use signex_altium_convert::Report;
use signex_altium_convert::libset::{
    Built, DatabaseSet, DbRow, LibraryOptions, SourceBody, SourceLib, build_library,
};
use signex_library::FootprintFile;
use signex_library::primitive::Footprint;

fn sample(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/samples")
        .join(name)
}

/// "Four pads" with one copper region over Pin1 (at the origin) and Pin2
/// (2 mm below), joining them.
fn footprints() -> SourceLib {
    footprints_with(
        &[(-10.0, -80.0), (10.0, -80.0), (10.0, 0.0), (-10.0, 0.0)],
        b"|KIND=0|",
    )
}

/// "Four pads" with one copper region of `outline` and `params` added.
fn footprints_with(outline: &[(f64, f64)], params: &[u8]) -> SourceLib {
    let mut lib = PcbLib::open(sample("Simple.PcbLib")).unwrap();
    let four = lib
        .footprints
        .iter_mut()
        .find(|f| f.name == "Four pads")
        .unwrap();
    // The sample stores Pin5 as an unplated hole with copper around it,
    // which refuses the footprint; plate it, so a refusal here is the
    // joined copper's own.
    four.primitives.pads[3].plated = true;
    four.primitives.regions.push(Region {
        common: Common {
            layer: Layer::TOP,
            ..Default::default()
        },
        kind: 0,
        outline: outline.iter().map(|&(x, y)| Pt::new(x, y)).collect(),
        params: Params::parse(params),
        outline_lossy: false,
        ..Default::default()
    });
    SourceLib {
        released: false,
        path: "/in/Simple.PcbLib".into(),
        name: "Simple".into(),
        body: SourceBody::Pcb(lib),
    }
}

fn pin(number: &str, name: &str, y: f64) -> Pin {
    Pin {
        name: name.into(),
        designator: number.into(),
        location: Pt::new(0.0, y),
        length: 200.0,
        owner_part_id: 1,
        ..Default::default()
    }
}

/// `Stacked` has Pin1 and Pin2 at one end (one electrical point); `Apart`
/// has them 100 mil apart.
fn symbols() -> SourceLib {
    let comp = |name: &str, pins: Vec<Pin>| Component {
        lib_reference: name.into(),
        part_count: 2,
        pins,
        ..Default::default()
    };
    SourceLib {
        released: false,
        path: "/in/parts.SchLib".into(),
        name: "parts".into(),
        body: SourceBody::Sch(SchLib {
            components: vec![
                comp(
                    "Stacked",
                    vec![pin("Pin1", "D", 0.0), pin("Pin2", "D", 0.0)],
                ),
                comp(
                    "Apart",
                    vec![pin("Pin1", "A", 0.0), pin("Pin2", "B", 100.0)],
                ),
            ],
            ..Default::default()
        }),
    }
}

fn database(symbols: &[&str]) -> SourceLib {
    let rows = symbols
        .iter()
        .enumerate()
        .map(|(i, s)| DbRow {
            key: format!("P{i}"),
            description: String::new(),
            params: Vec::new(),
            symbol: ("parts".into(), (*s).into()),
            footprints: vec![("Simple".into(), "Four pads".into())],
        })
        .collect();
    SourceLib {
        released: true,
        path: "/in/Parts.DbLib".into(),
        name: "Parts".into(),
        body: SourceBody::Database(DatabaseSet {
            table: "Parts".into(),
            rows,
            skipped: 0,
            released: true,
        }),
    }
}

fn convert(sources: &[SourceLib]) -> (Built, Report) {
    let mut report = Report::default();
    let built = build_library(
        sources,
        &LibraryOptions::fresh("Test"),
        &mut report,
        &mut |_, _, _| {},
    )
    .expect("builds");
    (built, report)
}

/// "Four pads" as written; `None` when it is not.
fn four_pads(b: &Built) -> Option<Footprint> {
    b.files
        .iter()
        .filter(|(p, _)| p.starts_with("footprints/"))
        .flat_map(|(_, t)| FootprintFile::from_toml_str(t).unwrap().footprints)
        .find(|f| f.name == "Four pads")
}

#[test]
fn copper_on_pads_every_row_lands_on_one_pin_is_a_pad_of_that_net() {
    let (b, report) = convert(&[symbols(), footprints(), database(&["Stacked", "Stacked"])]);
    let fp = four_pads(&b).expect("written");
    assert!(fp.pours.is_empty());
    assert_eq!(fp.pads.len(), 5);
    let joined = &fp.pads[4];
    assert_eq!(joined.number, "Pin1");
    let layers: Vec<&str> = joined.layers.iter().map(|l| l.as_str()).collect();
    assert_eq!(layers, ["Top Layer", "Top Solder"]);
    let item = report
        .items()
        .iter()
        .find(|i| i.code == "footprint.region_pads_joined")
        .unwrap();
    assert_eq!(item.detail["footprint"], "Four pads");
    assert_eq!(item.detail["pads"], serde_json::json!(["Pin1", "Pin2"]));
    assert_eq!(item.detail["pin"], "D");
    assert_eq!(item.detail["rows"], 2);
    assert!(
        !report
            .items()
            .iter()
            .any(|i| i.code == "footprint.not_written")
    );
}

#[test]
fn one_row_that_keeps_the_pads_apart_keeps_the_footprint_and_its_parts_out() {
    let (b, report) = convert(&[symbols(), footprints(), database(&["Stacked", "Apart"])]);
    assert!(four_pads(&b).is_none());
    let codes: Vec<&str> = report.items().iter().map(|i| i.code).collect();
    let refusal = report
        .items()
        .iter()
        .find(|i| i.code == "footprint.not_written")
        .unwrap();
    assert!(
        refusal
            .message
            .contains("joins pads Pin1, Pin2, which no database row proves one net"),
        "{}",
        refusal.message
    );
    assert!(!codes.contains(&"footprint.region_pads_joined"));
    // Both rows name the footprint, so neither part is written.
    assert_eq!(b.written.parts, 0);
    assert_eq!(
        codes
            .iter()
            .filter(|c| **c == "part.footprint_not_written")
            .count(),
        2
    );
}

/// A region linked to Pin2 (the 2nd record) that covers it and reaches up
/// onto Pin1: the pads are proven one net, and the region becomes Pin2's
/// outline. The items name Pin2, not the first number, and say that paste
/// opens over the outline.
#[test]
fn a_linked_region_of_proven_joined_pads_names_the_pad_it_changed() {
    let outline = [(-25.0, -95.0), (25.0, -95.0), (25.0, -10.0), (-25.0, -10.0)];
    let (b, report) = convert(&[
        symbols(),
        footprints_with(&outline, b"|KIND=0|PADINDEX=2|"),
        database(&["Stacked"]),
    ]);
    let fp = four_pads(&b).expect("written");
    assert_eq!(fp.pads.len(), 4, "no extra pad");
    assert!(matches!(
        fp.pads[1].shape,
        signex_library::primitive::footprint::PadShape::Custom(_)
    ));
    let shape = report
        .items()
        .iter()
        .find(|i| i.code == "footprint.region_pad_shape")
        .unwrap();
    assert_eq!(shape.detail["pad"], "Pin2");
    assert!(shape.message.contains("pad Pin2"), "{}", shape.message);
    assert!(shape.message.contains("paste open"), "{}", shape.message);
    let joined = report
        .items()
        .iter()
        .find(|i| i.code == "footprint.region_pads_joined")
        .unwrap();
    assert!(!joined.message.contains("no paste"), "{}", joined.message);
}

#[test]
fn without_rows_the_footprint_is_not_written() {
    let (b, report) = convert(&[symbols(), footprints()]);
    assert!(four_pads(&b).is_none());
    let item = report
        .items()
        .iter()
        .find(|i| i.code == "footprint.not_written")
        .unwrap();
    assert!(item.message.contains("Pin1, Pin2"), "{}", item.message);
}

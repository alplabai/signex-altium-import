//! Regions and fills in a library footprint, one footprint of each kind,
//! checked against the source geometry. The fixtures are the public sample
//! library with areas added in memory.

use altium_format::Params;
use altium_format::pcb::{Common, Fill, Layer, PcbLib, Region};
use altium_format::sch::Pt;
use signex_altium_convert::Report;
use signex_altium_convert::library::footprint_file;
use signex_altium_convert::report::Severity;
use signex_library::primitive::Footprint;
use signex_library::primitive::footprint::{
    FootprintFile, FpGraphic, FpGraphicKind, KeepoutForbid, PadKind, PadShape,
};

fn sample(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/samples")
        .join(name)
}

/// Source mils (Y up) as footprint mm (Y down).
fn at(x: f64, y: f64) -> [f64; 2] {
    [x * 0.0254, -y * 0.0254]
}

fn assert_same(got: &[[f64; 2]], want: &[[f64; 2]]) {
    assert_eq!(got.len(), want.len(), "{got:?} vs {want:?}");
    for (g, w) in got.iter().zip(want) {
        assert!(
            (g[0] - w[0]).abs() < 1e-4 && (g[1] - w[1]).abs() < 1e-4,
            "{got:?} vs {want:?}"
        );
    }
}

fn region(layer: Layer, params: &str, outline: &[(f64, f64)]) -> Region {
    Region {
        common: Common {
            layer,
            ..Default::default()
        },
        outline: outline.iter().map(|&(x, y)| Pt::new(x, y)).collect(),
        params: Params::parse(params.as_bytes()),
        kind: Params::parse(params.as_bytes()).i64("KIND").unwrap_or(0),
    }
}

/// `name` of the sample library with `regions` and `fills` added, written
/// and read back, and the report of the run.
fn convert(name: &str, regions: Vec<Region>, fills: Vec<Fill>) -> (Footprint, Report) {
    let mut lib = PcbLib::open(sample("Simple.PcbLib")).unwrap();
    let f = lib.footprints.iter_mut().find(|f| f.name == name).unwrap();
    f.primitives.regions.extend(regions);
    f.primitives.fills.extend(fills);
    let mut report = Report::default();
    let file = footprint_file(&lib, "Simple", &mut report);
    let back = FootprintFile::from_toml_str(&file.to_toml_string().unwrap()).unwrap();
    let fp = back
        .footprints
        .into_iter()
        .find(|f| f.name == name)
        .unwrap();
    (fp, report)
}

fn has_custom_pad(fp: &Footprint) -> bool {
    fp.pads
        .iter()
        .any(|p| matches!(p.shape, PadShape::Custom(_)))
}

fn codes(report: &Report) -> Vec<&str> {
    report.items().iter().map(|i| i.code).collect()
}

/// Where the board puts a pad's outline corners: turned by the pad's
/// rotation, then moved to the pad.
fn placed_outline(pad: &signex_library::primitive::footprint::Pad) -> Vec<[f64; 2]> {
    let PadShape::Custom(poly) = &pad.shape else {
        panic!("{:?}", pad.shape)
    };
    let (s, c) = pad.rotation.to_radians().sin_cos();
    poly.points
        .iter()
        .map(|p| {
            [
                pad.position[0] + p[0] * c - p[1] * s,
                pad.position[1] + p[0] * s + p[1] * c,
            ]
        })
        .collect()
}

fn filled_polygon(g: &FpGraphic) -> &[[f64; 2]] {
    assert!(g.filled);
    match &g.kind {
        FpGraphicKind::Polygon { vertices } => vertices,
        other => panic!("{other:?}"),
    }
}

/// No report item says "custom pad shape" for an area that is not one.
fn no_old_message(report: &Report) {
    assert!(
        report
            .items()
            .iter()
            .all(|i| !i.message.contains("custom pad shape")),
        "{:?}",
        codes(report)
    );
}

#[test]
fn a_copper_region_linked_to_a_pad_becomes_its_outline() {
    // An L around Pin1 (a 1 mm square at the origin), linked by PADINDEX.
    let l = [
        (-30.0, -30.0),
        (30.0, -30.0),
        (30.0, 10.0),
        (50.0, 10.0),
        (50.0, 30.0),
        (-30.0, 30.0),
    ];
    let (fp, report) = convert(
        "Four pads",
        vec![region(Layer::TOP, "|KIND=0|PADINDEX=1|", &l)],
        vec![],
    );
    assert_eq!(fp.pads.len(), 4);
    let pin1 = &fp.pads[0];
    assert_eq!(pin1.number, "Pin1");
    let want: Vec<_> = l.iter().map(|&(x, y)| at(x, y)).collect();
    assert_same(&placed_outline(pin1), &want);
    let held = signex_library::drawn_board_footprint(&fp);
    assert!(held.unheld_pads.is_empty(), "{:?}", held.unheld_pads);
    assert!(codes(&report).contains(&"footprint.region_pad_shape"));
    assert!(!codes(&report).contains(&"footprint.not_placeable"));
    no_old_message(&report);
}

#[test]
fn a_linked_region_of_a_turned_pad_lands_where_the_source_draws_it() {
    // The pad is 1 x 1.5 mm turned 90 degrees: 1.5 mm along x.
    let outline = [(-40.0, -25.0), (45.0, -25.0), (45.0, 25.0), (-40.0, 25.0)];
    let (fp, _) = convert(
        "Single Pad (0,0) Rotate 90",
        vec![region(Layer::TOP, "|PADINDEX=1|", &outline)],
        vec![],
    );
    let want: Vec<_> = outline.iter().map(|&(x, y)| at(x, y)).collect();
    assert_same(&placed_outline(&fp.pads[0]), &want);
}

#[test]
fn copper_touching_one_pad_is_a_copper_only_pad_of_its_number() {
    // A tab off Pin3's right edge, not linked.
    let tab = [(95.0, -5.0), (130.0, -5.0), (130.0, 5.0), (95.0, 5.0)];
    let (fp, report) = convert(
        "Four pads",
        vec![region(Layer::TOP, "|KIND=0|", &tab)],
        vec![],
    );
    assert_eq!(fp.pads.len(), 5);
    let extra = &fp.pads[4];
    assert_eq!(extra.number, "Pin3");
    assert_eq!(extra.kind, PadKind::Smd);
    let layers: Vec<&str> = extra.layers.iter().map(|l| l.as_str()).collect();
    assert_eq!(layers, ["Top Layer"], "copper only: no mask, no paste");
    let want: Vec<_> = tab.iter().map(|&(x, y)| at(x, y)).collect();
    assert_same(&placed_outline(extra), &want);
    assert!(
        signex_library::drawn_board_footprint(&fp)
            .unheld_pads
            .is_empty()
    );
    assert!(codes(&report).contains(&"footprint.region_pad_copper"));
    assert!(!codes(&report).contains(&"footprint.not_placeable"));
}

#[test]
fn free_copper_is_a_copper_area_and_marks_the_footprint() {
    let free = [(200.0, 200.0), (240.0, 200.0), (240.0, 240.0)];
    let (fp, report) = convert(
        "Four pads",
        vec![region(Layer::TOP, "|KIND=0|", &free)],
        vec![],
    );
    assert_eq!(fp.pours.len(), 1);
    assert_eq!(fp.pours[0].layer.as_str(), "Top Layer");
    let want: Vec<_> = free.iter().map(|&(x, y)| at(x, y)).collect();
    assert_same(&fp.pours[0].boundary.points, &want);
    let item = report
        .items()
        .iter()
        .find(|i| i.code == "footprint.not_placeable")
        .unwrap();
    assert_eq!(item.severity, Severity::Error);
    assert!(item.message.contains("Four pads"), "{}", item.message);
}

#[test]
fn a_paste_region_is_a_paste_aperture() {
    // A windowpane inside Pin1.
    let pane = [(-10.0, -10.0), (10.0, -10.0), (10.0, 10.0), (-10.0, 10.0)];
    let (fp, report) = convert(
        "Four pads",
        vec![region(Layer::TOP_PASTE, "|KIND=0|", &pane)],
        vec![],
    );
    assert_eq!(fp.paste_apertures.len(), 1);
    assert_eq!(fp.paste_apertures[0].layer.as_str(), "Top Paste");
    let want: Vec<_> = pane.iter().map(|&(x, y)| at(x, y)).collect();
    assert_same(&fp.paste_apertures[0].boundary.points, &want);
    assert!(!has_custom_pad(&fp));
    let item = report
        .items()
        .iter()
        .find(|i| i.code == "footprint.not_placeable")
        .unwrap();
    assert!(item.message.contains("paste apertures"), "{}", item.message);
    no_old_message(&report);
}

#[test]
fn a_mask_region_is_a_mask_opening() {
    let opening = [(-25.0, -25.0), (25.0, -25.0), (25.0, 25.0), (-25.0, 25.0)];
    let (fp, _) = convert(
        "Four pads",
        vec![region(Layer::BOTTOM_SOLDER, "|KIND=0|", &opening)],
        vec![],
    );
    assert_eq!(fp.mask_openings.len(), 1);
    assert_eq!(fp.mask_openings[0].layer.as_str(), "Bottom Solder");
    let want: Vec<_> = opening.iter().map(|&(x, y)| at(x, y)).collect();
    assert_same(&fp.mask_openings[0].boundary.points, &want);
}

#[test]
fn a_board_cutout_region_is_a_through_cutout() {
    let slot = [
        (-80.0, 60.0),
        (80.0, 60.0),
        (80.0, 70.0),
        (-80.0, 70.0),
        (-80.0, 60.0),
    ];
    let (fp, report) = convert(
        "Four pads",
        vec![region(
            Layer::MULTI_LAYER,
            "|LAYER=KEEPOUT|KEEPOUT=TRUE|ISBOARDCUTOUT=TRUE|KIND=0|",
            &slot,
        )],
        vec![],
    );
    assert_eq!(fp.cutouts.len(), 1);
    assert!(fp.cutouts[0].through);
    // The closing corner repeats the first and is not written twice.
    let want: Vec<_> = slot[..4].iter().map(|&(x, y)| at(x, y)).collect();
    assert_same(&fp.cutouts[0].boundary.points, &want);
    assert!(fp.keepouts.is_empty());
    assert!(fp.pads.len() == 4 && fp.pours.is_empty());
    no_old_message(&report);
}

#[test]
fn a_silk_region_is_a_filled_silk_polygon() {
    // A pin-1 triangle.
    let mark = [(-60.0, 30.0), (-45.0, 30.0), (-60.0, 15.0)];
    let (fp, report) = convert(
        "Four pads",
        vec![region(Layer::TOP_OVERLAY, "|KIND=0|", &mark)],
        vec![],
    );
    let want: Vec<_> = mark.iter().map(|&(x, y)| at(x, y)).collect();
    let added = fp.silk_f.last().unwrap();
    assert_same(filled_polygon(added), &want);
    assert!(!codes(&report).contains(&"footprint.not_placeable"));
}

#[test]
fn a_silk_fill_is_a_filled_silk_polygon_turned_about_its_middle() {
    // A 20 x 10 mil bar at (110, 105), turned 90 degrees: 10 wide, 20 high.
    let fill = Fill {
        common: Common {
            layer: Layer::TOP_OVERLAY,
            ..Default::default()
        },
        a: Pt::new(100.0, 100.0),
        b: Pt::new(120.0, 110.0),
        rotation: 90.0,
    };
    let (fp, report) = convert("Four pads", vec![], vec![fill]);
    let got = filled_polygon(fp.silk_f.last().unwrap());
    let want = [
        at(115.0, 95.0),
        at(115.0, 115.0),
        at(105.0, 115.0),
        at(105.0, 95.0),
    ];
    assert_same(got, &want);
    assert!(
        !codes(&report).contains(&"footprint.region_unconvertible"),
        "{:?}",
        codes(&report)
    );
}

#[test]
fn a_keepout_region_keeps_both_copper_layers_clear() {
    let area = [(150.0, -40.0), (190.0, -40.0), (190.0, 40.0), (150.0, 40.0)];
    let (fp, report) = convert(
        "Four pads",
        vec![region(
            Layer::KEEP_OUT,
            "|KIND=0|KEEPOUTRESTRICTIONS=7|",
            &area,
        )],
        vec![],
    );
    let layers: Vec<&str> = fp.keepouts.iter().map(|k| k.layer.as_str()).collect();
    assert_eq!(layers, ["Top Layer", "Bottom Layer"]);
    let want: Vec<_> = area.iter().map(|&(x, y)| at(x, y)).collect();
    for k in &fp.keepouts {
        assert_eq!(k.forbids, KeepoutForbid::All);
        assert_same(&k.boundary.points, &want);
    }
    assert!(codes(&report).contains(&"footprint.keepout_restrictions_merged"));
    let item = report
        .items()
        .iter()
        .find(|i| i.code == "footprint.not_placeable")
        .unwrap();
    assert!(item.message.contains("keepouts"), "{}", item.message);
}

#[test]
fn a_region_that_cannot_convert_marks_the_footprint_not_usable() {
    // A pour cutout (KIND=1) has no Signex footprint form.
    let hole = [(-10.0, -10.0), (10.0, -10.0), (10.0, 10.0)];
    let (fp, report) = convert(
        "Four pads",
        vec![region(Layer::TOP, "|KIND=1|", &hole)],
        vec![],
    );
    assert!(fp.pours.is_empty() && fp.keepouts.is_empty() && fp.cutouts.is_empty());
    assert_eq!(fp.pads.len(), 4);
    let item = report
        .items()
        .iter()
        .find(|i| i.code == "footprint.region_unconvertible")
        .unwrap();
    assert_eq!(item.severity, Severity::Error);
    assert!(item.message.contains("Four pads"), "{}", item.message);
    assert!(
        item.message.contains("cutout in a copper pour"),
        "{}",
        item.message
    );
    assert_eq!(item.detail["layer"], "TopCopper");
}

#[test]
fn a_padindex_naming_no_pad_is_reported_not_guessed() {
    let square = [(-30.0, -30.0), (30.0, -30.0), (30.0, 30.0), (-30.0, 30.0)];
    let (fp, report) = convert(
        "Four pads",
        vec![region(Layer::TOP, "|PADINDEX=9|", &square)],
        vec![],
    );
    assert_eq!(fp.pads.len(), 4);
    assert!(!has_custom_pad(&fp));
    assert!(codes(&report).contains(&"footprint.region_unconvertible"));
}

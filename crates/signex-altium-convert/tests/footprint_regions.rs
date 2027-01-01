//! Regions and fills in a library footprint, the narrow way: what is proven
//! is converted and checked against the source geometry; everything else
//! keeps the footprint from being written. The fixtures are the public
//! sample library with areas added in memory.

use altium_format::Params;
use altium_format::pcb::{self as apcb, Common, Fill, Layer, PcbLib, Region};
use altium_format::sch::Pt;
use signex_altium_convert::Report;
use signex_altium_convert::library::footprint_file;
use signex_altium_convert::report::Severity;
use signex_library::part_footprint::resolve_named_footprint;
use signex_library::primitive::footprint::{
    FootprintFile, FpGraphic, FpGraphicKind, Pad, PadKind, PadShape,
};
use signex_library::primitive::{Footprint, PrimitiveRef};
use signex_types::object_id::UuidV7Ids;
use signex_types::pcb_pad_mask::MaskValue;

fn sample(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/samples")
        .join(name)
}

/// Source mils (Y up) as footprint mm (Y down).
fn at(x: f64, y: f64) -> [f64; 2] {
    [x * 0.0254, -y * 0.0254]
}

fn ats(points: &[(f64, f64)]) -> Vec<[f64; 2]> {
    points.iter().map(|&(x, y)| at(x, y)).collect()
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
    let params = Params::parse(params.as_bytes());
    Region {
        common: Common {
            layer,
            ..Default::default()
        },
        outline: outline.iter().map(|&(x, y)| Pt::new(x, y)).collect(),
        kind: params.i64("KIND").unwrap_or(0),
        params,
        outline_lossy: false,
        ..Default::default()
    }
}

fn square(x: f64, y: f64, half: f64) -> Vec<(f64, f64)> {
    vec![
        (x - half, y - half),
        (x + half, y - half),
        (x + half, y + half),
        (x - half, y + half),
    ]
}

/// `name` of the sample library after `edit`, written and read back
/// (`None` when it is not written), and the report of the run.
fn convert_with(
    name: &str,
    edit: impl FnOnce(&mut apcb::Footprint),
) -> (Option<Footprint>, Report) {
    let mut lib = sample_lib();
    edit(lib.footprints.iter_mut().find(|f| f.name == name).unwrap());
    convert_lib(&lib, name)
}

/// The sample library with "Four pads" Pin5 plated. The sample stores Pin5
/// as an unplated hole with copper around it, which refuses the footprint
/// (`the_unedited_sample_four_pads_is_refused_for_its_unplated_ring`); the
/// tests here edit a footprint that is otherwise written, so each refusal
/// they expect has their own reason.
fn sample_lib() -> PcbLib {
    let mut lib = PcbLib::open(sample("Simple.PcbLib")).unwrap();
    let four = lib
        .footprints
        .iter_mut()
        .find(|f| f.name == "Four pads")
        .unwrap();
    assert_eq!(four.primitives.pads[3].name, "Pin5");
    assert!(!four.primitives.pads[3].plated, "the sample changed");
    four.primitives.pads[3].plated = true;
    lib
}

#[test]
fn the_unedited_sample_four_pads_is_refused_for_its_unplated_ring() {
    let lib = PcbLib::open(sample("Simple.PcbLib")).unwrap();
    let why = refused(convert_lib(&lib, "Four pads"), "Four pads");
    assert!(
        why.contains("pad Pin5 is an unplated hole with copper larger than the hole"),
        "{why}"
    );
}

fn convert_lib(lib: &PcbLib, name: &str) -> (Option<Footprint>, Report) {
    let mut report = Report::default();
    let fp = footprint_file(lib, "Simple", &mut report).and_then(|file| {
        let back = FootprintFile::from_toml_str(&file.to_toml_string().unwrap()).unwrap();
        back.footprints.into_iter().find(|f| f.name == name)
    });
    (fp, report)
}

fn with_regions(name: &str, regions: Vec<Region>) -> (Option<Footprint>, Report) {
    convert_with(name, |f| f.primitives.regions.extend(regions))
}

/// The footprint, which must be written, and the report.
fn written(got: (Option<Footprint>, Report)) -> (Footprint, Report) {
    let (fp, report) = got;
    let codes: Vec<&str> = report.items().iter().map(|i| i.code).collect();
    (
        fp.unwrap_or_else(|| panic!("not written: {codes:?}")),
        report,
    )
}

/// The refusal of a footprint that must not be written: its message.
fn refused(got: (Option<Footprint>, Report), name: &str) -> String {
    let (fp, report) = got;
    assert!(fp.is_none(), "{name} was written");
    let item = report
        .items()
        .iter()
        .find(|i| i.code == "footprint.not_written")
        .expect("a not_written item");
    assert_eq!(item.severity, Severity::Error);
    assert_eq!(item.id, None, "a footprint not written has no id");
    assert!(item.message.contains(name), "{}", item.message);
    item.message.clone()
}

/// The footprint as Signex places it on a board, or why it refuses.
fn places(fp: &Footprint) -> Result<signex_types::pcb::Footprint, String> {
    let address = PrimitiveRef::new(uuid::Uuid::from_u128(1), fp.uuid);
    resolve_named_footprint(&address, |_, _| Some(fp.clone()), &mut UuidV7Ids)
        .map(|r| r.footprint)
        .map_err(|e| format!("{e:?}"))
}

fn layers(pad: &Pad) -> Vec<&str> {
    pad.layers.iter().map(|l| l.as_str()).collect()
}

fn codes(report: &Report) -> Vec<&str> {
    report.items().iter().map(|i| i.code).collect()
}

/// No line of `report` speaks of a pad's own expansion.
fn no_expansion_line(report: &Report) -> bool {
    !report
        .items()
        .iter()
        .any(|i| i.message.contains("expansion"))
}

/// Where the board puts a pad's outline corners: turned by the pad's
/// rotation, then moved to the pad.
fn placed_outline(pad: &Pad) -> Vec<[f64; 2]> {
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

const WITH_PASTE: [&str; 3] = ["Top Layer", "Top Solder", "Top Paste"];

// ---- copper that is converted -------------------------------------------

#[test]
fn a_copper_region_linked_to_a_pad_it_covers_becomes_its_outline() {
    // An L around Pin1 (a 1 mm square at the origin), linked by PADINDEX.
    let l = [
        (-30.0, -30.0),
        (30.0, -30.0),
        (30.0, 10.0),
        (50.0, 10.0),
        (50.0, 30.0),
        (-30.0, 30.0),
    ];
    let (fp, report) = written(with_regions(
        "Four pads",
        vec![region(Layer::TOP, "|KIND=0|PADINDEX=1|", &l)],
    ));
    assert_eq!(fp.pads.len(), 4);
    assert_eq!(fp.pads[0].number, "Pin1");
    assert_same(&placed_outline(&fp.pads[0]), &ats(&l));
    places(&fp).unwrap();
    let item = report
        .items()
        .iter()
        .find(|i| i.code == "footprint.region_pad_shape")
        .unwrap();
    assert_eq!(item.severity, Severity::Approximated);
    assert!(
        item.message.contains("mask") && item.message.contains("paste"),
        "{}",
        item.message
    );
}

#[test]
fn a_linked_region_of_a_turned_pad_lands_where_the_source_draws_it() {
    // The pad is 1 x 1.5 mm turned 90 degrees: 1.5 mm along x.
    let outline = [(-40.0, -25.0), (45.0, -25.0), (45.0, 25.0), (-40.0, 25.0)];
    let (fp, _) = written(with_regions(
        "Single Pad (0,0) Rotate 90",
        vec![region(Layer::TOP, "|KIND=0|PADINDEX=1|", &outline)],
    ));
    assert_same(&placed_outline(&fp.pads[0]), &ats(&outline));
}

#[test]
fn a_linked_region_of_a_pad_turned_45_degrees_lands_where_the_source_draws_it() {
    // "0.5x0.5 2,0 R45" is the 8th record of "Pads Combined".
    let outline = [(60.0, -19.0), (98.0, -19.0), (98.0, 19.0), (60.0, 19.0)];
    let (fp, _) = written(with_regions(
        "Pads Combined",
        vec![region(Layer::TOP, "|KIND=0|PADINDEX=8|", &outline)],
    ));
    let pad = fp
        .pads
        .iter()
        .find(|p| p.number == "0.5x0.5 2,0 R45")
        .unwrap();
    assert_eq!(pad.rotation, 315.0);
    assert_same(&placed_outline(pad), &ats(&outline));
}

#[test]
fn a_linked_region_of_a_bottom_pad_is_its_outline_on_the_bottom() {
    // The bottom pad of "Pads Combined" is its 12th record.
    let outline = [(220.0, -12.0), (252.0, -12.0), (252.0, 12.0), (220.0, 12.0)];
    let (fp, _) = written(with_regions(
        "Pads Combined",
        vec![region(Layer::BOTTOM, "|KIND=0|PADINDEX=12|", &outline)],
    ));
    let pad = fp
        .pads
        .iter()
        .find(|p| p.number == "0.5x0.5 6,0 R0, Bot")
        .unwrap();
    assert_eq!(layers(pad)[0], "Bottom Layer");
    assert_same(&placed_outline(pad), &ats(&outline));
}

#[test]
fn copper_touching_one_pad_is_a_pad_of_its_number() {
    // A tab off Pin3's right edge, not linked.
    let tab = [(95.0, -5.0), (130.0, -5.0), (130.0, 5.0), (95.0, 5.0)];
    let (fp, report) = written(with_regions(
        "Four pads",
        vec![region(Layer::TOP, "|KIND=0|", &tab)],
    ));
    assert_eq!(fp.pads.len(), 5);
    let extra = &fp.pads[4];
    assert_eq!(extra.number, "Pin3");
    assert_eq!(extra.kind, PadKind::Smd);
    // Never paste; the mask is listed since a pad listing neither gets both.
    assert_eq!(layers(extra), ["Top Layer", "Top Solder"]);
    assert_same(&placed_outline(extra), &ats(&tab));
    places(&fp).unwrap();
    assert!(codes(&report).contains(&"footprint.region_pad_copper"));
}

#[test]
fn a_linked_region_of_a_through_hole_pad_is_a_top_pad_of_its_number() {
    // Pin5 (the 4th record) is drilled: its copper is on both sides, the
    // region only on top, so the region is a pad of its own.
    let cover = square(78.74, -78.74, 40.0);
    let (fp, _) = written(with_regions(
        "Four pads",
        vec![region(Layer::TOP, "|KIND=0|PADINDEX=4|", &cover)],
    ));
    assert_eq!(fp.pads.len(), 5);
    assert_eq!(fp.pads[3].number, "Pin5");
    assert!(!matches!(fp.pads[3].shape, PadShape::Custom(_)));
    assert_eq!(fp.pads[4].number, "Pin5");
    assert_eq!(layers(&fp.pads[4]), ["Top Layer", "Top Solder"]);
}

#[test]
fn two_linked_regions_over_one_pad_are_two_pads_and_neither_is_lost() {
    let a = square(0.0, 0.0, 25.0);
    let b = vec![(-22.0, -22.0), (30.0, -22.0), (30.0, 22.0), (-22.0, 22.0)];
    let (fp, _) = written(with_regions(
        "Four pads",
        vec![
            region(Layer::TOP, "|KIND=0|PADINDEX=1|", &a),
            region(Layer::TOP, "|KIND=0|PADINDEX=1|", &b),
        ],
    ));
    assert!(matches!(fp.pads[0].shape, PadShape::Rect));
    assert_eq!(fp.pads.len(), 6);
    assert_same(&placed_outline(&fp.pads[4]), &ats(&a));
    assert_same(&placed_outline(&fp.pads[5]), &ats(&b));
    assert!(fp.pads[4..].iter().all(|p| p.number == "Pin1"));
}

#[test]
fn a_u_whose_slot_runs_through_the_pad_is_not_its_outline() {
    let u = [
        (-30.0, -30.0),
        (30.0, -30.0),
        (30.0, 30.0),
        (2.0, 30.0),
        (2.0, -20.0),
        (-2.0, -20.0),
        (-2.0, 30.0),
        (-30.0, 30.0),
    ];
    let (fp, _) = written(with_regions(
        "Four pads",
        vec![region(Layer::TOP, "|KIND=0|PADINDEX=1|", &u)],
    ));
    assert!(matches!(fp.pads[0].shape, PadShape::Rect));
    assert_eq!(fp.pads.len(), 5);
    assert_same(&placed_outline(&fp.pads[4]), &ats(&u));
}

// ---- other layers that are converted ------------------------------------

#[test]
fn a_board_cutout_region_is_a_through_cutout_and_reported() {
    let slot = [
        (-80.0, 60.0),
        (80.0, 60.0),
        (80.0, 70.0),
        (-80.0, 70.0),
        (-80.0, 60.0),
    ];
    let (fp, report) = written(with_regions(
        "Four pads",
        vec![region(
            Layer::MULTI_LAYER,
            "|LAYER=KEEPOUT|KEEPOUT=TRUE|ISBOARDCUTOUT=TRUE|KIND=0|",
            &slot,
        )],
    ));
    assert_eq!(fp.cutouts.len(), 1);
    assert!(fp.cutouts[0].through);
    // The closing corner repeats the first and is not written twice.
    assert_same(&fp.cutouts[0].boundary.points, &ats(&slot[..4]));
    assert!(codes(&report).contains(&"footprint.cutout"));
}

#[test]
fn a_region_on_a_layer_named_as_an_outline_is_never_a_cutout() {
    let mut lib = sample_lib();
    // Mechanical 5 named as a component outline, with no layer-kind role.
    lib.params = Params::parse(b"|LAYER61NAME=Component Outline|");
    lib.layer_kinds.clear();
    let four = lib
        .footprints
        .iter_mut()
        .find(|f| f.name == "Four pads")
        .unwrap();
    four.primitives
        .regions
        .push(region(Layer(61), "|KIND=0|", &square(0.0, 0.0, 60.0)));
    let (fp, report) = written(convert_lib(&lib, "Four pads"));
    assert!(fp.cutouts.is_empty());
    assert!(!codes(&report).contains(&"footprint.cutout"));
    assert!(codes(&report).contains(&"footprint.graphic_layer_unmapped"));
}

#[test]
fn a_silk_region_is_a_filled_silk_polygon() {
    // A pin-1 triangle.
    let mark = [(-60.0, 30.0), (-45.0, 30.0), (-60.0, 15.0)];
    let (fp, _) = written(with_regions(
        "Four pads",
        vec![region(Layer::TOP_OVERLAY, "|KIND=0|", &mark)],
    ));
    assert_same(filled_polygon(fp.silk_f.last().unwrap()), &ats(&mark));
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
        expansion_bytes_set: false,
    };
    let (fp, _) = written(convert_with("Four pads", |f| f.primitives.fills.push(fill)));
    let want = ats(&[(115.0, 95.0), (115.0, 115.0), (105.0, 115.0), (105.0, 95.0)]);
    assert_same(filled_polygon(fp.silk_f.last().unwrap()), &want);
}

// ---- pads' own paste and mask -------------------------------------------

/// A pad whose own paste expansion removes its paste, as under windowpane
/// paste: Pin1 with -99999 mil.
fn without_own_paste(f: &mut apcb::Footprint) {
    f.primitives.pads[0].paste_expansion = Some(-99_999.0);
}

#[test]
fn a_pad_with_no_paste_of_its_own_lists_no_paste_and_places() {
    let (fp, report) = written(convert_with("Four pads", without_own_paste));
    let item = report
        .items()
        .iter()
        .find(|i| i.code == "footprint.pad_paste_removed")
        .expect("the lost paste opening is reported");
    // One line for the footprint (#91), naming the pad in its detail.
    assert_eq!(item.detail["pads"], serde_json::json!(["Pin1"]));
    assert_eq!(item.detail["footprint"], "Four pads");
    assert_eq!(item.stands_for(), 1);
    assert!(item.message.contains("Pin1"), "{}", item.message);
    assert_eq!(layers(&fp.pads[0]), ["Top Layer", "Top Solder"]);
    assert_eq!(layers(&fp.pads[1]), WITH_PASTE);
    // The flags stay on: the layers say where paste goes.
    assert!(fp.pads[0].paste_enabled_top && fp.pads[0].paste_enabled_bottom);
    let board = places(&fp).unwrap();
    assert!(!board.pads[0].layers.iter().any(|l| l.contains("Paste")));
    assert!(board.pads[1].layers.iter().any(|l| l.contains("Paste")));
}

/// #152: a library pad whose own paste expansion removes its paste (the
/// no-paste value, or one past half any pad's size) lists no paste layer,
/// so placed on a board it opens no paste either, by the rule the
/// fabrication images read: no paste among its opening layers. As in the
/// source, so it is said as info. Its neighbour still takes paste.
#[test]
fn a_removed_library_paste_opening_is_none_on_the_placed_pad() {
    use signex_types::pcb_layer::{BoardSide, TechnicalLayer};
    let is_paste =
        |l: &TechnicalLayer| matches!(l, TechnicalLayer::PasteTop | TechnicalLayer::PasteBottom);
    for expansion in [-99_999.0, -1_000.0] {
        let (fp, report) = written(convert_with("Four pads", |f| {
            f.primitives.pads[0].paste_expansion = Some(expansion);
        }));
        let item = (report.items().iter())
            .find(|i| i.code == "footprint.pad_paste_removed")
            .unwrap_or_else(|| panic!("{expansion}: {:?}", codes(&report)));
        assert_eq!(item.severity, Severity::Info, "{expansion}");
        let board = places(&fp).unwrap();
        let faces = board.pads[0].opening_layers(BoardSide::Top);
        assert!(!faces.iter().any(is_paste), "{expansion}: {faces:?}");
        let faces = board.pads[1].opening_layers(BoardSide::Top);
        assert!(faces.iter().any(is_paste), "{expansion}: {faces:?}");
    }
}

/// #130: a pad's own paste expansion is kept on the library pad and a
/// placed footprint carries it as the board pad's own value (Signex #4295),
/// so nothing is reported.
#[test]
fn a_pad_paste_expansion_of_its_own_reaches_the_placed_pad() {
    let (fp, report) = written(convert_with("Four pads", |f| {
        f.primitives.pads[1].paste_expansion = Some(-2.0);
    }));
    assert_eq!(fp.pads[1].paste_margin, Some(-0.0508));
    assert_eq!(layers(&fp.pads[1]), WITH_PASTE);
    assert!(no_expansion_line(&report), "{:?}", codes(&report));
    let board = places(&fp).unwrap();
    assert_eq!(
        board.pads[1].mask.paste,
        Some(MaskValue::Length { mm: -0.0508 })
    );
    assert!(fp.pads[0].paste_margin.is_none() && fp.pads[0].solder_mask_margin.is_none());
    assert!(
        board.pads[0].mask.is_rule(),
        "a pad with none keeps the rule"
    );
}

/// #130: a drilled pad's own solder mask margin, the same on both faces,
/// reaches the placed pad.
#[test]
fn a_drilled_pad_mask_expansion_of_its_own_reaches_the_placed_pad() {
    let (fp, report) = written(convert_with("Four pads", |f| {
        let pad = &mut f.primitives.pads[3];
        (pad.mask_expansion, pad.mask_expansion_bottom) = (Some(2.0), Some(2.0));
    }));
    assert_eq!(fp.pads[3].number, "Pin5");
    assert!(fp.pads[3].drill.is_some(), "Pin5 is drilled");
    assert_eq!(fp.pads[3].solder_mask_margin, Some(0.0508));
    assert!(no_expansion_line(&report), "{:?}", codes(&report));
    let board = places(&fp).unwrap();
    assert_eq!(board.pads[3].number, "Pin5");
    assert_eq!(
        board.pads[3].mask.solder,
        Some(MaskValue::Length { mm: 0.0508 })
    );
}

/// #130: a bottom surface pad's own mask and paste margins reach the
/// placed pad, on its bottom openings.
#[test]
fn a_bottom_surface_pad_margins_of_its_own_reach_the_placed_pad() {
    let (fp, report) = written(convert_with("Four pads", |f| {
        let pad = &mut f.primitives.pads[1];
        (pad.common.layer, pad.hole) = (Layer::BOTTOM, 0.0);
        pad.mask_expansion_bottom = Some(2.0);
        pad.paste_expansion = Some(-2.0);
    }));
    assert_eq!(fp.pads[1].solder_mask_margin, Some(0.0508));
    assert_eq!(fp.pads[1].paste_margin, Some(-0.0508));
    assert!(no_expansion_line(&report), "{:?}", codes(&report));
    let board = places(&fp).unwrap();
    assert!(
        board.pads[1].layers.iter().any(|l| l.starts_with("Bottom")),
        "{:?}",
        board.pads[1].layers
    );
    assert_eq!(
        board.pads[1].mask.solder,
        Some(MaskValue::Length { mm: 0.0508 })
    );
    assert_eq!(
        board.pads[1].mask.paste,
        Some(MaskValue::Length { mm: -0.0508 })
    );
}

/// #130: the same for a pad's own solder mask expansion.
#[test]
fn a_pad_mask_expansion_of_its_own_reaches_the_placed_pad() {
    let (fp, report) = written(convert_with("Four pads", |f| {
        f.primitives.pads[1].mask_expansion = Some(2.0);
    }));
    assert_eq!(fp.pads[1].solder_mask_margin, Some(0.0508));
    assert!(no_expansion_line(&report), "{:?}", codes(&report));
    let board = places(&fp).unwrap();
    assert_eq!(
        board.pads[1].mask.solder,
        Some(MaskValue::Length { mm: 0.0508 })
    );
}

/// #44: a plated library pad whose bottom copper differs from its top is
/// refused (a footprint pad has one size), so its bottom value is never
/// judged on a size the footprint does not keep.
#[test]
fn a_plated_pad_whose_bottom_copper_differs_is_refused() {
    let (fp, report) = convert_with("Four pads", |f| {
        let pad = &mut f.primitives.pads[1];
        pad.common.layer = Layer::MULTI_LAYER;
        (pad.hole, pad.plated) = (10.0, true);
        (pad.size_top, pad.size_bottom) = (Pt::new(40.0, 60.0), Pt::new(20.0, 40.0));
        pad.mask_expansion = Some(-12.0);
        pad.mask_expansion_bottom = Some(1.0);
    });
    assert!(fp.is_none());
    let refused = (report.items().iter())
        .find(|i| i.code == "footprint.not_written" && i.detail["footprint"] == "Four pads")
        .expect("refused");
    assert!(
        refused.message.contains("bottom copper of another size"),
        "{}",
        refused.message
    );
}

/// #44: an unplated hole may keep smaller copper on its bottom than on its
/// top (it is written: copper no larger than the hole). The source's
/// bottom is judged on its own bottom copper, the footprint pad on the top
/// size it keeps. Hole 50 mil, top 40 mil at -12 (16 mil open), bottom
/// 20 mil at +1 (22 mil open): both open, grown by other values. Judged on
/// the bottom copper alone, the footprint pad's -12 would close 20 mil, and
/// the bottom would read as lost.
#[test]
fn an_unplated_pad_bottom_value_is_judged_on_each_side_own_copper() {
    let unplated = |top: f64, bottom: f64| {
        written(convert_with("Four pads", |f| {
            let pad = &mut f.primitives.pads[1];
            pad.common.layer = Layer::MULTI_LAYER;
            (pad.hole, pad.plated) = (50.0, false);
            (pad.size_top, pad.size_bottom) = (Pt::new(40.0, 40.0), Pt::new(20.0, 20.0));
            pad.mask_expansion = Some(top);
            pad.mask_expansion_bottom = Some(bottom);
        }))
    };
    let (fp, report) = unplated(-12.0, 1.0);
    assert_eq!(fp.pads[1].solder_mask_margin, Some(-0.3048));
    assert!(codes(&report).contains(&"footprint.pad_mask_bottom_unheld"));
    assert!(!codes(&report).contains(&"footprint.pad_mask_bottom_lost"));
    // The other side: the source's -12 mil closes its 20 mil bottom, which
    // the footprint pad's +1 opens. Judged on the top size, the source's
    // -12 would leave 16 mil open, and the bottom would read as grown.
    let (_, report) = unplated(1.0, -12.0);
    let lost = (report.items().iter())
        .find(|i| i.code == "footprint.pad_mask_bottom_lost")
        .expect("lost");
    assert_eq!(lost.detail["outcome"], "opened");
    assert!(!codes(&report).contains(&"footprint.pad_mask_bottom_unheld"));
}

/// #47: a round drilled library pad whose mask is measured from its hole
/// (30 mil, +2 mil) on 60 mil copper takes the margin that grows it to the
/// 34 mil disk, -13 mil; a rectangle keeps its own value, reported.
#[test]
fn a_library_pad_mask_from_the_hole_is_held_on_a_circle() {
    let from_hole = |shape: apcb::PadShape| {
        convert_with("Four pads", |f| {
            let pad = &mut f.primitives.pads[1];
            pad.common.layer = Layer::MULTI_LAYER;
            (pad.hole, pad.plated) = (30.0, true);
            (pad.shape_top, pad.shape_bottom) = (shape, shape);
            let size = Pt::new(60.0, 60.0);
            (pad.size_top, pad.size_mid, pad.size_bottom) = (size, size, size);
            // One size and shape on every layer, as a library pad must be
            // (shape code 1 round, 2 rectangle).
            pad.layers = None;
            let code = if shape == apcb::PadShape::Round { 1 } else { 2 };
            pad.shape_codes = [code; 3];
            pad.mask_mode = Some(2);
            pad.mask_expansion = Some(2.0);
            pad.mask_from_hole = true;
        })
    };
    let (fp, report) = written(from_hole(apcb::PadShape::Round));
    assert_eq!(fp.pads[1].solder_mask_margin, Some(-0.3302));
    assert!(!codes(&report).contains(&"footprint.pad_mask_from_hole"));
    let (fp, report) = written(from_hole(apcb::PadShape::Rect));
    assert_eq!(fp.pads[1].solder_mask_margin, Some(0.0508));
    assert!(codes(&report).contains(&"footprint.pad_mask_from_hole"));
}

/// #47: a held library pad is judged on the one size it keeps, the top.
/// An unplated 70 mil hole with 60 mil top and 50 mil bottom copper, +2
/// mil: the disk is 74 mil on both faces, and the footprint pad's margin,
/// +7 mil on its 60 mil, opens 74 mil on both: nothing to say.
#[test]
fn a_held_library_pad_is_judged_on_the_size_it_keeps() {
    let (fp, report) = written(convert_with("Four pads", |f| {
        let pad = &mut f.primitives.pads[1];
        pad.common.layer = Layer::MULTI_LAYER;
        (pad.hole, pad.plated) = (70.0, false);
        (pad.shape_top, pad.shape_bottom) = (apcb::PadShape::Round, apcb::PadShape::Round);
        (pad.size_top, pad.size_bottom) = (Pt::new(60.0, 60.0), Pt::new(50.0, 50.0));
        pad.mask_mode = Some(2);
        pad.mask_expansion = Some(2.0);
        pad.mask_from_hole = true;
    }));
    assert_eq!(fp.pads[1].solder_mask_margin, Some(0.1778));
    let said = |c: &&str| c.starts_with("footprint.pad_mask_from_hole");
    assert!(!codes(&report).iter().any(said));
}

/// #54: a surface pad on the bottom takes its bottom face's corner, the
/// one its per-layer block keeps there (before, the footprint was refused
/// as holding only the top one).
#[test]
fn a_bottom_surface_pad_takes_its_bottom_corner() {
    let (fp, _) = written(convert_with("Four pads", |f| {
        let pad = &mut f.primitives.pads[1];
        (pad.common.layer, pad.hole) = (Layer::BOTTOM, 0.0);
        pad.shape_bottom = apcb::PadShape::RoundedRect;
        (pad.corner_radius_pct, pad.corner_radius_pct_bottom) = (50, 30);
        let mut layers = pad.layers.clone().unwrap_or_default();
        layers.shapes = Some(vec![9; 32]);
        layers.corner_radii = vec![50; 32];
        layers.corner_radii[31] = 30;
        pad.layers = Some(layers);
    }));
    assert_eq!(fp.pads[1].shape, PadShape::RoundRect { radius_ratio: 0.15 });
    assert_eq!(fp.pads[1].corner_radius_pct, Some(30.0));
}

/// #54: a plated library pad keeps one corner, so one whose bottom corner
/// differs from its top is refused, also with no per-layer block to say
/// so (main shape code 4 on every face, corners 50 and 20).
#[test]
fn a_plated_pad_whose_bottom_corner_differs_is_refused() {
    let why = refused(
        convert_with("Four pads", |f| {
            let pad = &mut f.primitives.pads[1];
            pad.common.layer = Layer::MULTI_LAYER;
            (pad.hole, pad.plated) = (10.0, true);
            (pad.size_mid, pad.size_bottom) = (pad.size_top, pad.size_top);
            pad.shape_codes = [4, 4, 4];
            let rounded = apcb::PadShape::RoundedRect;
            (pad.shape_top, pad.shape_bottom) = (rounded, rounded);
            (pad.corner_radius_pct, pad.corner_radius_pct_bottom) = (50, 20);
            pad.layers = None;
        }),
        "Four pads",
    );
    assert!(
        why.contains("a bottom corner other than the top one"),
        "{why}"
    );
}

/// #44: a footprint pad has one solder mask margin, the top one; a
/// separate bottom value that differs is reported, an equal one is not.
#[test]
fn a_pad_separate_bottom_mask_value_is_reported_not_carried() {
    // Pad 1 drilled, top +2 mil kept, a separate bottom value.
    let drilled = |bottom: f64| {
        written(convert_with("Four pads", |f| {
            let pad = &mut f.primitives.pads[1];
            pad.common.layer = Layer::MULTI_LAYER;
            (pad.hole, pad.plated) = (10.0, true);
            pad.mask_expansion = Some(2.0);
            pad.mask_expansion_bottom = Some(bottom);
        }))
    };
    // Both open, grown by different values.
    let (fp, report) = drilled(-3.0);
    assert_eq!(fp.pads[1].solder_mask_margin, Some(0.0508));
    assert!(codes(&report).contains(&"footprint.pad_mask_bottom_unheld"));
    assert!(!codes(&report).contains(&"footprint.pad_mask_bottom_lost"));
    // The bottom value closes it; the footprint pad opens it.
    let (_, report) = drilled(-1000.0);
    assert!(codes(&report).contains(&"footprint.pad_mask_bottom_lost"));
    assert!(!codes(&report).contains(&"footprint.pad_mask_bottom_unheld"));
    let bottom_said = |report: &Report| {
        codes(report)
            .iter()
            .any(|c| c.starts_with("footprint.pad_mask_bottom"))
    };
    // Equal values say nothing.
    let (_, report) = drilled(2.0);
    assert!(!bottom_said(&report));
    // A surface pad on the bottom takes its bottom value as its margin.
    let (fp, report) = written(convert_with("Four pads", |f| {
        let pad = &mut f.primitives.pads[1];
        (pad.common.layer, pad.hole) = (Layer::BOTTOM, 0.0);
        pad.mask_expansion = Some(2.0);
        pad.mask_expansion_bottom = Some(-3.0);
    }));
    assert_eq!(fp.pads[1].solder_mask_margin, Some(-0.0762));
    assert!(!bottom_said(&report));
}

#[test]
fn a_pad_whose_own_mask_expansion_removes_its_mask_lists_no_mask() {
    let (fp, report) = written(convert_with("Four pads", |f| {
        f.primitives.pads[1].mask_expansion = Some(-99_999.0);
    }));
    assert_eq!(layers(&fp.pads[1]), ["Top Layer", "Top Paste"]);
    let item = report
        .items()
        .iter()
        .find(|i| i.code == "footprint.pad_mask_removed")
        .expect("the lost mask opening is reported");
    assert_eq!(item.detail["pad"], "Pin2");
}

#[test]
fn a_mode_byte_other_than_0_1_2_is_not_written_and_0_follows_the_rule_unreported() {
    let why = refused(
        convert_with("Four pads", |f| f.primitives.pads[0].paste_mode = Some(3)),
        "Four pads",
    );
    assert!(why.contains("paste mode byte 3"), "{why}");
    let why = refused(
        convert_with("Four pads", |f| f.primitives.pads[0].mask_mode = Some(7)),
        "Four pads",
    );
    assert!(why.contains("mask mode byte 7"), "{why}");
    // Mode 0 is read as following the rule and converts exactly as 1
    // (assumed, `docs/FORMAT_NOTES.md`).
    // The reader decides it: neither gives the pad a value of its own
    // (`altium-format`, `a_pad_in_the_rule_mode_keeps_the_rule_cache`).
    // Here the pads keep their expansions, one set on purpose, so the
    // conversion is pinned not to read the byte on its own.
    let with_mode = |mode: u8| {
        written(convert_with("Four pads", |f| {
            f.primitives.pads[1].paste_expansion = Some(-2.0);
            for p in &mut f.primitives.pads {
                p.paste_mode = Some(mode);
                p.mask_mode = Some(mode);
            }
        }))
    };
    let lands = |fp: &Footprint| -> Vec<(Option<f64>, Option<f64>, Vec<String>)> {
        fp.pads
            .iter()
            .map(|p| {
                let on = layers(p).iter().map(|l| l.to_string()).collect();
                (p.paste_margin, p.solder_mask_margin, on)
            })
            .collect()
    };
    let (fp, report) = with_mode(0);
    let (rule_fp, _) = with_mode(1);
    assert_eq!(lands(&fp), lands(&rule_fp));
    assert_eq!(fp.pads[1].paste_margin, Some(-0.0508));
    // The whole sample library is converted, and its "Single Pad (1,0)"
    // has a mode-0 pad of its own: nothing about either is reported.
    assert!(
        report
            .items()
            .iter()
            .all(|i| !i.code.contains("pad_mode") && !i.message.contains("mode byte")),
        "{:?}",
        codes(&report)
    );
}

// ---- lands a library pad cannot hold -------------------------------------

#[test]
fn copper_drawn_as_lines_arcs_or_text_is_not_written() {
    let why = refused(
        convert_with("Four pads", |f| {
            f.primitives.tracks.push(apcb::Track {
                common: Common {
                    layer: Layer::TOP,
                    ..Default::default()
                },
                a: Pt::new(0.0, 0.0),
                b: Pt::new(0.0, -78.0),
                width: 10.0,
            });
        }),
        "Four pads",
    );
    assert!(why.contains("1 copper track"), "{why}");
    let why = refused(
        convert_with("Four pads", |f| {
            f.primitives.arcs.push(apcb::Arc {
                common: Common {
                    layer: Layer::BOTTOM,
                    ..Default::default()
                },
                radius: 10.0,
                end: 90.0,
                width: 5.0,
                ..Default::default()
            });
        }),
        "Four pads",
    );
    assert!(
        why.contains("1 copper track(s), arc(s) or text(s)"),
        "{why}"
    );
    let why = refused(
        convert_with("Four pads", |f| {
            f.primitives.texts.push(apcb::Text {
                common: Common {
                    layer: Layer::TOP,
                    ..Default::default()
                },
                text: "X".into(),
                height: 40.0,
                ..Default::default()
            });
        }),
        "Four pads",
    );
    assert!(
        why.contains("1 copper track(s), arc(s) or text(s)"),
        "{why}"
    );
}

#[test]
fn a_record_type_that_is_not_read_is_not_written() {
    let why = refused(
        convert_with("Four pads", |f| {
            f.primitives.skipped.insert(16, 2);
        }),
        "Four pads",
    );
    assert!(why.contains("2 record(s) of type 16"), "{why}");
}

#[test]
fn a_via_outside_the_pads_is_not_written() {
    let why = refused(
        convert_with("Four pads", |f| {
            f.primitives.vias.push(apcb::Via {
                position: Pt::new(200.0, 200.0),
                diameter: 20.0,
                ..Default::default()
            });
        }),
        "Four pads",
    );
    assert!(why.contains("1 of its 1 via(s)"), "{why}");
    // Half on Pin1, half off.
    let why = refused(
        convert_with("Four pads", |f| {
            f.primitives.vias.push(apcb::Via {
                position: Pt::new(19.0, 0.0),
                diameter: 10.0,
                ..Default::default()
            });
        }),
        "Four pads",
    );
    assert!(why.contains("1 of its 1 via(s)"), "{why}");
}

#[test]
fn a_via_inside_copper_a_region_adds_to_a_pad_is_written_and_reported() {
    // A tab off Pin3 becomes a pad of Pin3; the via lies in the tab.
    let tab = [(95.0, -10.0), (140.0, -10.0), (140.0, 10.0), (95.0, 10.0)];
    let (_, report) = written(convert_with("Four pads", |f| {
        f.primitives
            .regions
            .push(region(Layer::TOP, "|KIND=0|", &tab));
        f.primitives.vias.push(apcb::Via {
            position: Pt::new(125.0, 0.0),
            diameter: 12.0,
            ..Default::default()
        });
    }));
    assert!(codes(&report).contains(&"footprint.via_dropped"));
}

#[test]
fn a_square_hole_is_not_written() {
    let why = refused(
        convert_with("Four pads", |f| {
            f.primitives.pads[3].hole_shape = apcb::HoleShape::Square;
        }),
        "Four pads",
    );
    assert!(why.contains("square hole"), "{why}");
}

#[test]
fn a_through_hole_pad_of_another_bottom_or_inner_size_is_not_written() {
    let why = refused(
        convert_with("Four pads", |f| {
            f.primitives.pads[3].size_bottom = Pt::new(70.0, 70.0);
        }),
        "Four pads",
    );
    assert!(why.contains("bottom copper"), "{why}");
    let why = refused(
        convert_with("Four pads", |f| {
            f.primitives.pads[3].size_mid = Pt::new(70.0, 70.0);
        }),
        "Four pads",
    );
    assert!(why.contains("inner-layer copper"), "{why}");
}

#[test]
fn copper_offset_from_the_hole_or_an_unread_layer_block_is_not_written() {
    let why = refused(
        convert_with("Four pads", |f| {
            let mut offsets = vec![0.0; 64];
            offsets[0] = 5.0;
            f.primitives.pads[3].layers = Some(apcb::PadLayers {
                mid_sizes: vec![Pt::new(59.0551, 59.0551); 29],
                mid_shapes: vec![1; 29],
                offsets,
                shapes: None,
                corner_radii: vec![0; 32],
            });
        }),
        "Four pads",
    );
    assert!(why.contains("copper offset"), "{why}");
    let why = refused(
        convert_with("Four pads", |f| {
            f.primitives.pads[0].size_and_shape_unread = true;
        }),
        "Four pads",
    );
    assert!(why.contains("does not read whole"), "{why}");
}

#[test]
fn a_pad_on_a_layer_its_kind_cannot_lie_on_is_not_written() {
    // A pad with no hole on the paste layer would become top copper.
    let why = refused(
        convert_with("Four pads", |f| {
            f.primitives.pads[0].common.layer = Layer::TOP_PASTE;
        }),
        "Four pads",
    );
    assert!(why.contains("no hole and lies on layer 35"), "{why}");
    // A drilled pad on one layer would get copper on both sides.
    let why = refused(
        convert_with("Four pads", |f| {
            f.primitives.pads[3].common.layer = Layer::TOP;
        }),
        "Four pads",
    );
    assert!(why.contains("drilled but lies on layer 1 alone"), "{why}");
}

#[test]
fn an_unplated_hole_with_copper_around_it_is_not_written() {
    // Pin5: a 1.5 mm pad around a 1 mm hole, made unplated.
    let why = refused(
        convert_with("Four pads", |f| {
            f.primitives.pads[3].plated = false;
        }),
        "Four pads",
    );
    assert!(why.contains("unplated hole with copper"), "{why}");
    // No larger than the hole: a plain unplated hole, written.
    let (fp, _) = written(convert_with("Four pads", |f| {
        let pin5 = &mut f.primitives.pads[3];
        pin5.plated = false;
        pin5.size_top = Pt::new(pin5.hole, pin5.hole);
        pin5.size_mid = pin5.size_top;
        pin5.size_bottom = pin5.size_top;
    }));
    assert_eq!(fp.pads[3].kind, PadKind::NptHole);
}

/// Copper with corners that is as large as an unplated hole reaches past
/// it at the corners: the footprint is written, and the lost corners said.
#[test]
fn corners_around_an_unplated_hole_are_written_away_and_said() {
    // `scale` sizes square copper on a round hole as a share of the drill.
    let sized = |shape: apcb::PadShape, slot: bool, scale: f64| {
        move |f: &mut apcb::Footprint| {
            let pin5 = &mut f.primitives.pads[3];
            pin5.plated = false;
            let size = if slot {
                pin5.hole_shape = apcb::HoleShape::Slot;
                pin5.slot_length = 80.0;
                Pt::new(80.0, pin5.hole)
            } else {
                Pt::new(pin5.hole * scale, pin5.hole * scale)
            };
            (pin5.size_top, pin5.size_mid, pin5.size_bottom) = (size, size, size);
            (pin5.shape_top, pin5.shape_bottom) = (shape, shape);
        }
    };
    let hole = |shape: apcb::PadShape, slot: bool| sized(shape, slot, 1.0);
    let corners = |report: &Report| -> Vec<String> {
        report
            .items()
            .iter()
            .filter(|i| i.code == "footprint.unplated_corners_dropped")
            .map(|i| i.message.clone())
            .collect()
    };
    let (fp, report) = written(convert_with("Four pads", hole(apcb::PadShape::Rect, false)));
    assert_eq!(fp.pads[3].kind, PadKind::NptHole);
    assert_eq!(
        corners(&report),
        [
            "footprint Four pads: copper corners around the unplated hole of pad(s) Pin5 are not written"
        ]
    );
    let (_, report) = written(convert_with(
        "Four pads",
        hole(apcb::PadShape::Round, false),
    ));
    assert!(corners(&report).is_empty());
    let (_, report) = written(convert_with("Four pads", hole(apcb::PadShape::Rect, true)));
    assert_eq!(corners(&report).len(), 1);
    // A square smaller than the drill still reaches past a round hole at
    // its corners (0.75 of the drill: corners at 0.53 of it from the
    // centre); at 0.6 of the drill they stay inside (0.42).
    let (_, report) = written(convert_with(
        "Four pads",
        sized(apcb::PadShape::Rect, false, 0.75),
    ));
    assert_eq!(corners(&report).len(), 1);
    let (_, report) = written(convert_with(
        "Four pads",
        sized(apcb::PadShape::Rect, false, 0.6),
    ));
    assert!(corners(&report).is_empty());
}

/// An unplated slot is judged along its own axis: copper as long and as
/// wide as the slot is no ring; copper wider across it is, and so is inner
/// copper larger than the slot.
#[test]
fn an_unplated_slot_is_judged_along_its_axis_and_on_every_layer() {
    let slot = |turn: f64, copper: Pt, mid: Pt| {
        move |f: &mut apcb::Footprint| {
            let pin5 = &mut f.primitives.pads[3];
            pin5.plated = false;
            pin5.hole_shape = apcb::HoleShape::Slot;
            pin5.slot_length = 80.0;
            pin5.hole_rotation = turn;
            pin5.size_top = copper;
            pin5.size_bottom = copper;
            pin5.size_mid = mid;
        }
    };
    let (along, across) = (Pt::new(80.0, 39.3701), Pt::new(39.3701, 80.0));
    let (fp, _) = written(convert_with("Four pads", slot(0.0, along, along)));
    assert_eq!(fp.pads[3].kind, PadKind::NptHole);
    written(convert_with("Four pads", slot(90.0, across, across)));
    // The slot runs along y, the copper along x: a ring across the slot.
    let why = refused(
        convert_with("Four pads", slot(90.0, along, along)),
        "Four pads",
    );
    assert!(why.contains("unplated hole with copper"), "{why}");
    // Top and bottom fit, the inner layers do not.
    let why = refused(
        convert_with("Four pads", slot(0.0, along, Pt::new(90.0, 50.0))),
        "Four pads",
    );
    assert!(why.contains("unplated hole with copper"), "{why}");
}

#[test]
fn a_courtyard_of_too_many_lines_is_its_bounding_box_not_a_refusal() {
    // A thousand courtyard lines (Mechanical 15 is the sample's courtyard):
    // past the limit the loop search is not run.
    let (fp, report) = written(convert_with("Four pads", |f| {
        for i in 0..1000 {
            let x = f64::from(i);
            f.primitives.tracks.push(apcb::Track {
                common: Common {
                    layer: Layer(71),
                    ..Default::default()
                },
                a: Pt::new(x, 0.0),
                b: Pt::new(x + 1.0, 1.0),
                width: 1.0,
            });
        }
    }));
    assert_eq!(fp.courtyard.points.len(), 4);
    assert!(codes(&report).contains(&"footprint.courtyard_open_bbox"));
    // The item names the count and the limit (review of 4b4e67e3, ruling 1).
    let item = report
        .items()
        .iter()
        .find(|i| i.code == "footprint.courtyard_open_bbox")
        .expect("the bounding box item");
    assert!(
        item.message
            .contains("lines, more than the 500 that are searched"),
        "{}",
        item.message
    );
    assert!(item.detail["lines"].as_u64().is_some_and(|n| n >= 1000));
    assert_eq!(item.detail["limit"], 500);
}

#[test]
fn a_footprint_too_large_to_check_is_not_written() {
    // One silkscreen region of 15000 corners: its outline tests alone would
    // take about 2e8 steps, past the budget, before any of them runs.
    let corners: Vec<(f64, f64)> = (0..15000)
        .map(|i| {
            let a = std::f64::consts::TAU * f64::from(i) / 15000.0;
            (200.0 + 50.0 * a.cos(), 50.0 * a.sin())
        })
        .collect();
    let why = refused(
        with_regions(
            "Four pads",
            vec![region(Layer::TOP_OVERLAY, "|KIND=0|", &corners)],
        ),
        "Four pads",
    );
    assert!(why.contains("too large to check"), "{why}");
}

#[test]
fn a_slot_on_a_turned_pad_is_not_written() {
    // A quarter turn either way, and a turn just short of a half turn.
    for turn in [90.0, 270.0, 179.0] {
        let why = refused(
            convert_with("Four pads", |f| {
                slotted(0.0)(f);
                f.primitives.pads[3].rotation = turn;
            }),
            "Four pads",
        );
        assert!(why.contains("whether the slot turns with the pad"), "{why}");
    }
}

/// A slot centred on a pad turned exactly half a turn lies where it lay:
/// written, with the slot as stored (its length, and its own turn negated
/// for the Y flip).
#[test]
fn a_slot_on_a_pad_turned_half_a_turn_is_written_where_it_lies() {
    for (hole_turn, written_turn) in [(0.0, None), (90.0, Some(270.0))] {
        let (fp, _) = written(convert_with("Four pads", |f| {
            slotted(hole_turn)(f);
            f.primitives.pads[3].rotation = 180.0;
        }));
        let pin5 = &fp.pads[3];
        assert_eq!(pin5.rotation, 180.0);
        let drill = pin5.drill.as_ref().unwrap();
        assert!((drill.slot_length.unwrap() - 2.032).abs() < 1e-6);
        assert_eq!(
            pin5.hole_rotation_deg, written_turn,
            "hole turn {hole_turn}"
        );
    }
    // A hole turned other than by a quarter turn stays refused for that
    // reason (which way such an angle runs is not proven), half turn or not.
    let why = refused(
        convert_with("Four pads", |f| {
            slotted(30.0)(f);
            f.primitives.pads[3].rotation = 180.0;
        }),
        "Four pads",
    );
    assert!(why.contains("slot turned 30"), "{why}");
    assert!(!why.contains("whether the slot turns"), "{why}");
}

#[test]
fn a_half_turn_does_not_excuse_another_turned_slot_or_an_offset() {
    // Pin5 at a half turn, Pin2 made a slotted hole at three quarters.
    let why = refused(
        convert_with("Four pads", |f| {
            slotted(0.0)(f);
            f.primitives.pads[3].rotation = 180.0;
            let pin2 = &mut f.primitives.pads[1];
            pin2.hole = 15.0;
            pin2.plated = true;
            pin2.common.layer = Layer::MULTI_LAYER;
            pin2.hole_shape = apcb::HoleShape::Slot;
            pin2.slot_length = 30.0;
            pin2.rotation = 270.0;
        }),
        "Four pads",
    );
    assert!(why.contains("pad Pin2 has a slot and is turned"), "{why}");
    assert!(!why.contains("pad Pin5 has a slot and is turned"), "{why}");
    // A half-turned slot whose copper is offset from the hole.
    let why = refused(
        convert_with("Four pads", |f| {
            slotted(0.0)(f);
            let pin5 = &mut f.primitives.pads[3];
            pin5.rotation = 180.0;
            let mut offsets = vec![0.0; 64];
            offsets[0] = 5.0;
            pin5.layers = Some(apcb::PadLayers {
                mid_sizes: vec![Pt::new(59.0551, 59.0551); 29],
                mid_shapes: vec![1; 29],
                offsets,
                shapes: None,
                corner_radii: vec![0; 32],
            });
        }),
        "Four pads",
    );
    assert!(why.contains("copper offset"), "{why}");
}

#[test]
fn a_pad_with_neither_mask_nor_paste_is_not_written() {
    let why = refused(
        convert_with("Four pads", |f| {
            f.primitives.pads[1].mask_expansion = Some(-99_999.0);
            f.primitives.pads[1].paste_expansion = Some(-99_999.0);
        }),
        "Four pads",
    );
    assert!(why.contains("no solder mask opening"), "{why}");
}

/// Option 1 of the paste ruling (paste-only pads with no number) is not
/// used: such a pad reaches the board naming no copper layer, and a board
/// gives a pad that names none copper of its footprint's side.
#[test]
fn a_paste_only_pad_names_no_copper_on_the_board() {
    let (mut fp, _) = written(convert_with("Four pads", |_| {}));
    fp.pads.push(Pad {
        kind: PadKind::Smd,
        shape: PadShape::Rect,
        size: [0.3, 0.3],
        layers: vec![signex_library::primitive::footprint::LayerId::new(
            "Top Paste",
        )],
        ..Default::default()
    });
    let board = places(&fp).unwrap();
    let paste_only = board.pads.last().unwrap();
    assert_eq!(paste_only.layers, ["TopPaste"]);
    assert_eq!(paste_only.pad_type, signex_types::pcb::PadType::Smd);
}

/// A placed pad keeps its library pad's paste margin as its own value
/// (Signex #4295; the earlier "no field on the board pad" rule was reversed
/// by the maintainer on 2026-12-28).
#[test]
fn a_board_pad_keeps_its_library_paste_margin() {
    let (fp, _) = written(convert_with("Four pads", |f| {
        f.primitives.pads[0].paste_expansion = Some(-5.0);
    }));
    assert_eq!(fp.pads[0].paste_margin, Some(-0.127));
    let board = places(&fp).unwrap();
    assert_eq!(
        board.pads[0].mask.paste,
        Some(MaskValue::Length { mm: -0.127 })
    );
}

// ---- slots, vias, unread data, courtyard ---------------------------------

fn slotted(turn: f64) -> impl FnOnce(&mut apcb::Footprint) {
    move |f| {
        let pad = &mut f.primitives.pads[3];
        pad.hole_shape = apcb::HoleShape::Slot;
        pad.slot_length = 80.0;
        pad.hole_rotation = turn;
    }
}

#[test]
fn a_slotted_footprint_is_named_and_not_approximated() {
    let (_, report) = written(convert_with("Four pads", slotted(90.0)));
    let item = report
        .items()
        .iter()
        .find(|i| i.code == "footprint.slotted_drill")
        .unwrap();
    assert_eq!(item.severity, Severity::Info);
    assert!(item.message.contains("Four pads"), "{}", item.message);
}

#[test]
fn a_slot_turned_other_than_a_quarter_turn_is_not_written() {
    let why = refused(convert_with("Four pads", slotted(45.0)), "Four pads");
    assert!(why.contains("slot turned 45"), "{why}");
    let why = refused(convert_with("Four pads", slotted(f64::NAN)), "Four pads");
    assert!(why.contains("slot turned NaN"), "{why}");
}

#[test]
fn vias_in_a_footprint_are_reported() {
    let (_, report) = written(convert_with("Four pads", |f| {
        f.primitives.vias.push(apcb::Via::default());
    }));
    assert!(codes(&report).contains(&"footprint.via_dropped"));
}

#[test]
fn data_after_the_end_of_the_primitive_list_is_not_written() {
    let why = refused(
        convert_with("Four pads", |f| {
            f.primitives.skipped.insert(0, 1);
        }),
        "Four pads",
    );
    assert!(why.contains("end of its primitive list"), "{why}");
}

#[test]
fn courtyard_lines_inside_the_outline_are_drawn_and_not_reported() {
    // The sample's chip footprint draws six courtyard lines; the outline
    // is the rectangle of four, and the other two are drawn on their
    // courtyard layer (#114). Both lie inside the outline's box, so the
    // board's courtyard box is the same with them and nothing is said (#137).
    let (fp, report) = written(convert_with("CAPC1608X09L", |_| {}));
    assert_eq!(fp.courtyard.points.len(), 4);
    let drawn = (fp.layer_graphics.iter())
        .filter(|g| g.layer.as_str().contains("Courtyard"))
        .count();
    assert_eq!(drawn, 2);
    assert!(
        codes(&report)
            .iter()
            .all(|c| *c != "footprint.courtyard_lines_drawn")
    );
    assert!(
        codes(&report)
            .iter()
            .all(|c| *c != "footprint.courtyard_second_outline")
    );
}

/// "Four pads" with Mechanical 40 the top courtyard and Mechanical 41 the
/// bottom one, after `edit` (it is given both layers).
fn with_courtyards(edit: impl FnOnce(&mut apcb::Footprint, Layer, Layer)) -> (Footprint, Report) {
    let (top, bottom) = (Layer::mechanical_n(40), Layer::mechanical_n(41));
    let mut lib = sample_lib();
    lib.layer_kinds.insert(top, apcb::LayerKind::CourtyardTop);
    lib.layer_kinds
        .insert(bottom, apcb::LayerKind::CourtyardBottom);
    let f = lib
        .footprints
        .iter_mut()
        .find(|f| f.name == "Four pads")
        .unwrap();
    edit(f, top, bottom);
    written(convert_lib(&lib, "Four pads"))
}

fn track(layer: Layer, a: (f64, f64), b: (f64, f64), width: f64) -> apcb::Track {
    apcb::Track {
        common: Common {
            layer,
            ..Default::default()
        },
        a: Pt::new(a.0, a.1),
        b: Pt::new(b.0, b.1),
        width,
    }
}

/// The closed `corners` as tracks of `width` mils on `layer`.
fn outline_tracks(layer: Layer, corners: &[(f64, f64)], width: f64) -> Vec<apcb::Track> {
    (corners.iter())
        .zip(corners.iter().cycle().skip(1))
        .map(|(&a, &b)| track(layer, a, b, width))
        .collect()
}

/// The footprint's other-layer graphics on `layer` (a board layer token).
fn drawn_on<'a>(fp: &'a Footprint, layer: &str) -> Vec<&'a FpGraphic> {
    (fp.layer_graphics.iter())
        .filter(|g| g.layer.as_str() == layer)
        .map(|g| &g.graphic)
        .collect()
}

/// The items of `code` about the edited footprint: the whole sample
/// library is converted, and its other footprints report their own
/// courtyard lines (CAPC1608X09L draws two).
fn items_of<'a>(report: &'a Report, code: &str) -> Vec<&'a signex_altium_convert::report::Item> {
    (report.items().iter())
        .filter(|i| i.code == code && i.detail["footprint"] == "Four pads")
        .collect()
}

#[test]
fn a_second_courtyard_outline_and_a_cross_are_drawn_on_their_own_layers() {
    let (fp, report) = with_courtyards(|f, top, bottom| {
        // The largest closed outline is the courtyard; a smaller one on
        // the same layer is its second outline; the cross is on the
        // bottom courtyard layer.
        f.primitives
            .tracks
            .extend(outline_tracks(top, &square(0.0, 0.0, 1000.0), 5.0));
        f.primitives
            .tracks
            .extend(outline_tracks(top, &square(3000.0, 0.0, 200.0), 6.0));
        f.primitives
            .tracks
            .push(track(bottom, (-100.0, 0.0), (100.0, 0.0), 4.0));
        f.primitives
            .tracks
            .push(track(bottom, (0.0, -100.0), (0.0, 100.0), 4.0));
    });
    assert_eq!(fp.courtyard.points.len(), 4);
    for p in &fp.courtyard.points {
        assert!((p[0].abs() - 25.4).abs() < 1e-6, "{p:?}");
    }
    let second = items_of(&report, "footprint.courtyard_second_outline");
    assert_eq!(second.len(), 1, "{:?}", codes(&report));
    assert_eq!(second[0].detail["footprint"], "Four pads");
    assert_eq!(second[0].detail["outline"], 2);
    assert_eq!(second[0].detail["corners"], 4);
    // The cross lies inside the outline's box, so the board's courtyard
    // box is unchanged and it is not reported (#137); it is still drawn.
    let loose = items_of(&report, "footprint.courtyard_lines_drawn");
    assert!(loose.is_empty(), "{loose:?}");
    // The second rectangle stays on the top layer at its own width (6 mil).
    let top = drawn_on(&fp, "TopCourtyard");
    assert_eq!(top.len(), 4);
    for g in &top {
        assert!(matches!(g.kind, FpGraphicKind::Line { .. }), "{g:?}");
        assert!((g.stroke_width - 0.1524).abs() < 1e-6, "{g:?}");
    }
    // The cross is two lines, still on the bottom layer, 4 mil wide.
    let bottom = drawn_on(&fp, "BottomCourtyard");
    assert_eq!(bottom.len(), 2);
    for g in &bottom {
        assert!((g.stroke_width - 0.1016).abs() < 1e-6, "{g:?}");
    }
}

/// #137: only loose courtyard lines that reach outside the outline's box
/// are reported, as only they grow the board's courtyard box: a line
/// ending on the outline's edge does not, one passing it by a mil does.
#[test]
fn only_courtyard_lines_reaching_outside_the_outline_are_reported() {
    let (fp, report) = with_courtyards(|f, top, _| {
        f.primitives
            .tracks
            .extend(outline_tracks(top, &square(0.0, 0.0, 1000.0), 5.0));
        f.primitives
            .tracks
            .push(track(top, (0.0, 0.0), (1000.0, 500.0), 5.0));
        f.primitives
            .tracks
            .push(track(top, (0.0, 0.0), (500.0, 1001.0), 5.0));
    });
    assert_eq!(fp.courtyard.points.len(), 4);
    assert_eq!(drawn_on(&fp, "TopCourtyard").len(), 2);
    let loose = items_of(&report, "footprint.courtyard_lines_drawn");
    assert_eq!(loose.len(), 1, "{:?}", codes(&report));
    assert_eq!(loose[0].detail["segments"], 1);
    let outside = loose[0].detail["outside_mm"].as_f64().unwrap();
    assert!((outside - 0.0254).abs() < 1e-9, "{outside}");
    assert!(
        loose[0].message.contains("0.0254 mm past its box"),
        "{}",
        loose[0].message
    );
}

/// #137 review: the line width is left out, as Signex boxes a courtyard
/// line by its centreline: a wide line whose centreline ends on the
/// outline's edge is not said, though its stroke passes it.
#[test]
fn a_courtyard_line_is_boxed_by_its_centreline() {
    let (_, report) = with_courtyards(|f, top, _| {
        f.primitives
            .tracks
            .extend(outline_tracks(top, &square(0.0, 0.0, 1000.0), 5.0));
        f.primitives
            .tracks
            .push(track(top, (0.0, 0.0), (1000.0, 0.0), 50.0));
    });
    assert!(items_of(&report, "footprint.courtyard_lines_drawn").is_empty());
}

/// #137 review: a circle whose whole circle stays inside the outline's
/// box is drawn and not said.
#[test]
fn a_courtyard_circle_inside_the_outline_is_not_said() {
    let (fp, report) = with_courtyards(|f, top, _| {
        f.primitives
            .tracks
            .extend(outline_tracks(top, &square(0.0, 0.0, 1000.0), 5.0));
        f.primitives.arcs.push(apcb::Arc {
            common: Common {
                layer: top,
                ..Default::default()
            },
            center: Pt::new(500.0, 500.0),
            radius: 100.0,
            start: 0.0,
            end: 360.0,
            width: 5.0,
        });
    });
    assert_eq!(drawn_on(&fp, "TopCourtyard").len(), 1);
    assert!(items_of(&report, "footprint.courtyard_lines_drawn").is_empty());
}

/// #137 review: a further closed outline (here a region) is said only when
/// it reaches outside the outline's box, with how far: a body rectangle
/// inside is not; one passing the edge by 300 mil is, 7.62 mm.
#[test]
fn a_further_outline_is_said_only_outside_the_outline() {
    let (fp, report) = with_courtyards(|f, top, _| {
        f.primitives
            .tracks
            .extend(outline_tracks(top, &square(0.0, 0.0, 1000.0), 5.0));
        f.primitives
            .regions
            .push(region(top, "|KIND=0|", &square(0.0, 0.0, 200.0)));
        f.primitives
            .regions
            .push(region(top, "|KIND=0|", &square(1100.0, 0.0, 200.0)));
    });
    assert_eq!(drawn_on(&fp, "TopCourtyard").len(), 2);
    let second = items_of(&report, "footprint.courtyard_second_outline");
    assert_eq!(second.len(), 1, "{:?}", codes(&report));
    let outside = second[0].detail["outside_mm"].as_f64().unwrap();
    assert!((outside - 7.62).abs() < 1e-9, "{outside}");
}

/// #137: an arc counts as its whole circle, as Signex boxes a courtyard
/// arc by its centre and radius: a quarter arc inside the outline whose
/// circle passes it is reported.
#[test]
fn a_courtyard_arc_counts_as_its_whole_circle() {
    let (_, report) = with_courtyards(|f, top, _| {
        f.primitives
            .tracks
            .extend(outline_tracks(top, &square(0.0, 0.0, 1000.0), 5.0));
        f.primitives.arcs.push(apcb::Arc {
            common: Common {
                layer: top,
                ..Default::default()
            },
            center: Pt::new(900.0, 0.0),
            radius: 200.0,
            start: 90.0,
            end: 180.0,
            width: 5.0,
        });
    });
    let loose = items_of(&report, "footprint.courtyard_lines_drawn");
    assert_eq!(loose.len(), 1, "{:?}", codes(&report));
}

#[test]
fn a_courtyard_region_that_is_not_the_outline_keeps_its_fill() {
    let inner = square(3000.0, 0.0, 200.0);
    let (fp, report) = with_courtyards(|f, top, _| {
        f.primitives
            .tracks
            .extend(outline_tracks(top, &square(0.0, 0.0, 1000.0), 5.0));
        f.primitives.regions.push(region(top, "|KIND=0|", &inner));
    });
    assert_eq!(fp.courtyard.points.len(), 4);
    let top = drawn_on(&fp, "TopCourtyard");
    assert_eq!(top.len(), 1, "{top:?}");
    assert_same(filled_polygon(top[0]), &ats(&inner));
    assert_eq!(
        items_of(&report, "footprint.courtyard_second_outline").len(),
        1
    );
    assert!(items_of(&report, "footprint.courtyard_lines_drawn").is_empty());
}

#[test]
fn courtyard_arcs_with_every_chord_left_over_stay_arcs() {
    let (fp, report) = with_courtyards(|f, top, _| {
        f.primitives
            .tracks
            .extend(outline_tracks(top, &square(0.0, 0.0, 1000.0), 5.0));
        let arc = |center: Pt, end: f64| apcb::Arc {
            common: Common {
                layer: top,
                ..Default::default()
            },
            center,
            radius: 100.0,
            start: 0.0,
            end,
            width: 8.0,
        };
        // A pin-1 circle, and a quarter arc that closes nothing.
        f.primitives.arcs.push(arc(Pt::new(3000.0, 0.0), 360.0));
        f.primitives.arcs.push(arc(Pt::new(0.0, 3000.0), 90.0));
    });
    let top = drawn_on(&fp, "TopCourtyard");
    assert_eq!(top.len(), 2, "{top:?}");
    for g in &top {
        assert!((g.stroke_width - 0.2032).abs() < 1e-6, "{g:?}");
    }
    assert!(top.iter().any(|g| matches!(
        &g.kind,
        FpGraphicKind::Circle { radius, .. } if (radius - 2.54).abs() < 1e-6
    )));
    assert!(top.iter().any(|g| matches!(
        &g.kind,
        FpGraphicKind::Arc { start_deg, end_deg, .. }
            if (start_deg - 270.0).abs() < 1e-6 && end_deg.abs() < 1e-6
    )));
    // A circle alone is no second outline: it and the quarter arc are two
    // drawings.
    assert!(items_of(&report, "footprint.courtyard_second_outline").is_empty());
    let loose = items_of(&report, "footprint.courtyard_lines_drawn");
    assert_eq!(loose.len(), 1);
    assert_eq!(loose[0].detail["segments"], 2);
}

// ---- refusals: none of these is written ----------------------------------

#[test]
fn free_copper_is_not_written() {
    let why = refused(
        with_regions(
            "Four pads",
            vec![region(
                Layer::TOP,
                "|KIND=0|",
                &[(200.0, 200.0), (240.0, 200.0), (240.0, 240.0)],
            )],
        ),
        "Four pads",
    );
    assert!(why.contains("touches no pad"), "{why}");
}

#[test]
fn a_linked_region_that_also_touches_a_second_pad_is_not_written() {
    // Linked to Pin1, running down onto Pin2.
    let bar = [(-10.0, -80.0), (10.0, -80.0), (10.0, 0.0), (-10.0, 0.0)];
    let why = refused(
        with_regions(
            "Four pads",
            vec![region(Layer::TOP, "|KIND=0|PADINDEX=1|", &bar)],
        ),
        "Four pads",
    );
    assert!(why.contains("Pin1, Pin2"), "{why}");
}

#[test]
fn a_chain_of_regions_joining_two_pads_is_not_written() {
    // A touches only Pin1, B only Pin2; they meet edge to edge.
    let a = [(-10.0, -40.0), (10.0, -40.0), (10.0, 0.0), (-10.0, 0.0)];
    let b = [(-10.0, -80.0), (10.0, -80.0), (10.0, -40.0), (-10.0, -40.0)];
    let why = refused(
        with_regions(
            "Four pads",
            vec![
                region(Layer::TOP, "|KIND=0|", &a),
                region(Layer::TOP, "|KIND=0|", &b),
            ],
        ),
        "Four pads",
    );
    assert!(why.contains("Pin1, Pin2"), "{why}");
}

#[test]
fn a_link_to_a_pad_the_region_does_not_touch_is_not_written() {
    let why = refused(
        with_regions(
            "Four pads",
            vec![region(
                Layer::TOP,
                "|KIND=0|PADINDEX=1|",
                &square(300.0, 300.0, 10.0),
            )],
        ),
        "Four pads",
    );
    assert!(why.contains("does not touch"), "{why}");
}

#[test]
fn a_link_naming_no_pad_or_no_number_is_not_written() {
    let square = square(0.0, 0.0, 30.0);
    for (link, reason) in [
        ("|KIND=0|PADINDEX=9|", "names record 9, which is no pad"),
        ("|KIND=0|PADINDEX=-1|", "PADINDEX=-1 is not a record number"),
        ("|KIND=0|PADINDEX=x|", "PADINDEX=x is not a record number"),
    ] {
        let why = refused(
            with_regions("Four pads", vec![region(Layer::TOP, link, &square)]),
            "Four pads",
        );
        assert!(why.contains(reason), "{why}");
    }
}

#[test]
fn a_region_of_an_unconfirmed_kind_is_not_written() {
    let square = square(0.0, 0.0, 30.0);
    let why = refused(
        with_regions("Four pads", vec![region(Layer::TOP, "|KIND=1|", &square)]),
        "Four pads",
    );
    assert!(why.contains("cutout in a copper pour"), "{why}");
    // KIND=2 flagged a board cutout is no cutout until a file shows it
    // (unflagged, it is a named outline: see below); no KIND is no kind.
    for (params, reason) in [
        (
            "|KIND=2|ISBOARDCUTOUT=TRUE|",
            "its kind 2 is not one any file read so far confirms",
        ),
        ("|ISBOARDCUTOUT=TRUE|", "states no kind"),
    ] {
        let why = refused(
            with_regions("Four pads", vec![region(Layer::TOP, params, &square)]),
            "Four pads",
        );
        assert!(why.contains(reason), "{why}");
    }
}

/// A named outline (kind 2), which the source never draws, and a cavity
/// (kind 4), which Signex has no place for, are left out and said, as on a
/// board: the footprint is written (it was refused whole).
#[test]
fn a_named_outline_or_a_cavity_is_left_out_and_the_footprint_written() {
    let square = square(0.0, 0.0, 30.0);
    let before = written(convert_with("Four pads", |_| {})).0;
    for layer in [Layer(57), Layer::TOP] {
        for (params, code) in [
            ("|KIND=2|", "footprint.region_not_drawn"),
            ("|KIND=4|", "footprint.cavity_dropped"),
        ] {
            let r = region(layer, params, &square);
            let (fp, report) = written(with_regions("Four pads", vec![r]));
            assert!(codes(&report).contains(&code), "{params} on {layer:?}");
            let what = format!("{params} on {layer:?}");
            assert_eq!(fp.layer_graphics, before.layer_graphics, "{what}");
        }
    }
}

fn track_on(layer: Layer, keepout: bool) -> apcb::Track {
    apcb::Track {
        common: Common {
            layer,
            keepout,
            ..Default::default()
        },
        a: Pt::new(0.0, 80.0),
        b: Pt::new(40.0, 80.0),
        width: 5.0,
    }
}

/// #3133 review: a fill on a mechanical layer is a filled layer graphic;
/// a line on solder mask or paste is a stroked opening there, and the
/// footprint is written (a mask or paste region or fill would refuse it);
/// lines on the drill drawing and the notes layer are kept on those
/// layers. A footprint with layer graphics writes snxfpt/1.7 or later.
#[test]
fn other_known_layers_keep_their_graphics() {
    let mut lib = sample_lib();
    let four = lib
        .footprints
        .iter_mut()
        .find(|f| f.name == "Four pads")
        .unwrap();
    four.primitives.fills.push(Fill {
        common: Common {
            layer: Layer(60),
            ..Default::default()
        },
        a: Pt::new(70.0, -10.0),
        b: Pt::new(90.0, 10.0),
        rotation: 0.0,
        expansion_bytes_set: false,
    });
    for layer in [
        Layer::TOP_SOLDER,
        Layer::BOTTOM_PASTE,
        Layer::DRILL_DRAWING,
        Layer::DRILL_GUIDE,
    ] {
        four.primitives.tracks.push(track_on(layer, false));
    }
    let mut report = Report::default();
    let file = footprint_file(&lib, "Simple", &mut report).expect("a file");
    let text = file.to_toml_string().unwrap();
    let first = text.lines().next().unwrap();
    let minor: String = (first.split("snxfpt/1.").nth(1).unwrap_or_default().chars())
        .take_while(char::is_ascii_digit)
        .collect();
    assert!(minor.parse::<u32>().unwrap() >= 7, "{first}");
    let back = FootprintFile::from_toml_str(&text).unwrap();
    let fp = (back.footprints.iter())
        .find(|f| f.name == "Four pads")
        .expect("written");
    let layers: Vec<(&str, bool)> = (fp.layer_graphics.iter())
        .map(|g| (g.layer.as_str(), g.graphic.filled))
        .collect();
    for want in [
        ("Mechanical4", true),
        ("TopSolderMask", false),
        ("BottomPaste", false),
        ("DrillDrawing", false),
        ("Notes", false),
    ] {
        assert!(layers.contains(&want), "{want:?} in {layers:?}");
    }
}

/// The drop message names why: the board outline, or no such layer; a
/// keepout line, flagged or on the keep-out layer, is never drawn (not even
/// on the solder mask, where it would open the mask) and is reported.
#[test]
fn dropped_graphics_say_why_and_keepout_lines_are_never_drawn() {
    let mut lib = sample_lib();
    lib.params = Params::parse(b"|LAYER61NAME=Component Outline|");
    lib.layer_kinds.clear();
    let four = lib
        .footprints
        .iter_mut()
        .find(|f| f.name == "Four pads")
        .unwrap();
    for (layer, keepout) in [
        (Layer(61), false),
        (Layer(80), false),
        (Layer::TOP_SOLDER, true),
        (Layer::KEEP_OUT, false),
    ] {
        four.primitives.tracks.push(track_on(layer, keepout));
    }
    let (fp, report) = written(convert_lib(&lib, "Four pads"));
    let drawn: Vec<&str> = fp.layer_graphics.iter().map(|g| g.layer.as_str()).collect();
    for layer in ["EdgeCuts", "Unmapped80", "TopSolderMask"] {
        assert!(!drawn.contains(&layer), "{layer} in {drawn:?}");
    }
    let messages: Vec<&str> = (report.items().iter())
        .filter(|i| i.code == "footprint.graphic_layer_unmapped")
        .map(|i| i.message.as_str())
        .collect();
    for want in [
        "graphic on EdgeCuts dropped: a footprint does not draw the board's edge",
        "graphic on Unmapped80 dropped: no such layer",
    ] {
        assert!(messages.contains(&want), "{want} in {messages:?}");
    }
    let keepouts = (report.items().iter()).filter(|i| i.code == "footprint.keepout_line_dropped");
    assert_eq!(keepouts.count(), 2);
}

/// #3133: graphics on a mechanical layer (a line, an arc, a text and a
/// plain region) are the footprint's own layer graphics on that layer, not
/// dropped, and survive the written file.
#[test]
fn mechanical_graphics_are_kept_on_their_layer() {
    let got = convert_with("Four pads", |f| {
        let common = Common {
            // Mechanical 4: the sample names 2 and 3 as courtyards.
            layer: Layer(60),
            ..Default::default()
        };
        f.primitives.tracks.push(apcb::Track {
            common,
            a: Pt::new(0.0, 80.0),
            b: Pt::new(40.0, 80.0),
            width: 5.0,
        });
        f.primitives.arcs.push(apcb::Arc {
            common,
            center: Pt::new(0.0, -80.0),
            radius: 10.0,
            start: 0.0,
            end: 90.0,
            width: 5.0,
        });
        f.primitives.texts.push(apcb::Text {
            common,
            text: "M3".into(),
            position: Pt::new(0.0, 100.0),
            height: 20.0,
            ..Default::default()
        });
        f.primitives
            .regions
            .push(region(Layer(60), "|KIND=0|", &square(80.0, 0.0, 10.0)));
    });
    let (fp, report) = written(got);
    assert!(!codes(&report).contains(&"footprint.graphic_layer_unmapped"));
    // The footprint's own graphics on other layers, if any, stay as they
    // were; the four added ones are on Mechanical4.
    let mech4: Vec<_> = (fp.layer_graphics.iter())
        .filter(|g| g.layer.as_str() == "Mechanical4")
        .collect();
    assert_eq!(mech4.len(), 4, "{:?}", fp.layer_graphics);
    let filled = mech4.iter().filter(|g| g.graphic.filled).count();
    assert_eq!(filled, 1, "the region is a filled polygon");
}

/// The keepout rule also covers silkscreen: a keepout-flagged line on the
/// top overlay was drawn as silkscreen before; it is not.
#[test]
fn a_keepout_line_on_silkscreen_is_not_drawn() {
    let got = convert_with("Four pads", |f| {
        f.primitives.tracks.push(track_on(Layer::TOP_OVERLAY, true));
    });
    let before = written(convert_with("Four pads", |_| {})).0.silk_f.len();
    let (fp, report) = written(got);
    assert_eq!(fp.silk_f.len(), before);
    assert!(codes(&report).contains(&"footprint.keepout_line_dropped"));
}

/// A keepout-flagged line or arc on a courtyard layer (Mechanical 15 in
/// the sample) is a rule: it does not join the courtyard outline.
#[test]
fn a_keepout_line_on_a_courtyard_layer_joins_no_courtyard() {
    let before = written(convert_with("Four pads", |_| {})).0.courtyard;
    let got = convert_with("Four pads", |f| {
        f.primitives.tracks.push(track_on(Layer(71), true));
        f.primitives.arcs.push(apcb::Arc {
            common: Common {
                layer: Layer(71),
                keepout: true,
                ..Default::default()
            },
            center: Pt::new(0.0, -80.0),
            radius: 10.0,
            start: 0.0,
            end: 90.0,
            width: 5.0,
        });
    });
    let (fp, report) = written(got);
    assert_eq!(fp.courtyard.points, before.points);
    let dropped = codes(&report)
        .into_iter()
        .filter(|c| *c == "footprint.keepout_line_dropped")
        .count();
    assert_eq!(dropped, 2);
}

#[test]
fn a_region_whose_outline_was_not_read_whole_is_not_written() {
    let mut r = region(Layer::TOP_OVERLAY, "|KIND=0|", &square(0.0, 0.0, 30.0));
    r.outline_lossy = true;
    let why = refused(with_regions("Four pads", vec![r]), "Four pads");
    assert!(why.contains("not read whole"), "{why}");
}

#[test]
fn keepouts_paste_and_mask_regions_are_not_written() {
    let square = square(0.0, 0.0, 10.0);
    for (layer, word) in [
        (Layer::KEEP_OUT, "keepout"),
        (Layer::TOP_PASTE, "paste window"),
        (Layer::BOTTOM_SOLDER, "solder mask opening"),
    ] {
        let why = refused(
            with_regions("Four pads", vec![region(layer, "|KIND=0|", &square)]),
            "Four pads",
        );
        assert!(why.contains(word), "{why}");
    }
    // A keepout fill, and copper flagged keepout.
    let fill = Fill {
        common: Common {
            layer: Layer::KEEP_OUT,
            ..Default::default()
        },
        a: Pt::new(150.0, 0.0),
        b: Pt::new(160.0, 10.0),
        rotation: 0.0,
        expansion_bytes_set: false,
    };
    let why = refused(
        convert_with("Four pads", |f| f.primitives.fills.push(fill)),
        "Four pads",
    );
    assert!(why.contains("1 keepout region(s) or fill(s)"), "{why}");
    let mut flagged = region(Layer::TOP, "|KIND=0|", &square);
    flagged.common.keepout = true;
    let why = refused(with_regions("Four pads", vec![flagged]), "Four pads");
    assert!(why.contains("1 keepout region(s) or fill(s)"), "{why}");
}

#[test]
fn paste_windows_on_a_pad_without_paste_are_not_written_and_say_why() {
    let windows: Vec<Region> = [(-17.0, -17.0), (2.0, -17.0), (-17.0, 2.0), (2.0, 2.0)]
        .iter()
        .map(|&(x, y)| {
            region(
                Layer::TOP_PASTE,
                "|KIND=0|",
                &[(x, y), (x + 15.0, y), (x + 15.0, y + 15.0), (x, y + 15.0)],
            )
        })
        .collect();
    let why = refused(
        convert_with("Four pads", |f| {
            without_own_paste(f);
            f.primitives.regions.extend(windows);
        }),
        "Four pads",
    );
    assert!(
        why.contains("4 paste window") && why.contains("no form a board places"),
        "{why}"
    );
}

#[test]
fn copper_on_an_inner_layer_is_not_written() {
    let why = refused(
        with_regions(
            "Four pads",
            vec![region(Layer(2), "|KIND=0|", &square(0.0, 0.0, 30.0))],
        ),
        "Four pads",
    );
    assert!(
        why.contains("copper on an inner layer or on every layer"),
        "{why}"
    );
}

#[test]
fn only_the_refused_footprint_is_left_out_and_nothing_else_is_said_of_it() {
    let (_, report) = with_regions(
        "Four pads",
        vec![
            region(Layer::TOP_PASTE, "|KIND=0|", &square(0.0, 0.0, 10.0)),
            // Would be reported as written copper if the footprint were.
            region(
                Layer::TOP,
                "|KIND=0|",
                &[(95.0, -5.0), (130.0, -5.0), (130.0, 5.0)],
            ),
        ],
    );
    assert!(!codes(&report).contains(&"footprint.region_pad_copper"));
    let mut lib = sample_lib();
    let count = footprint_file(&lib, "Simple", &mut Report::default())
        .unwrap()
        .footprints
        .len();
    lib.footprints
        .iter_mut()
        .find(|f| f.name == "Four pads")
        .unwrap()
        .primitives
        .regions
        .push(region(
            Layer::TOP_PASTE,
            "|KIND=0|",
            &square(0.0, 0.0, 10.0),
        ));
    let file = footprint_file(&lib, "Simple", &mut Report::default()).unwrap();
    assert_eq!(file.footprints.len(), count - 1);
}

#[test]
fn a_library_whose_every_footprint_is_refused_gives_no_file() {
    let mut lib = sample_lib();
    for f in &mut lib.footprints {
        f.primitives.skipped.insert(0, 1);
    }
    let mut report = Report::default();
    assert!(footprint_file(&lib, "Simple", &mut report).is_none());
    let refused = codes(&report)
        .iter()
        .filter(|c| **c == "footprint.not_written")
        .count();
    assert_eq!(refused, lib.footprints.len());
}

/// #3: a library region whose keepout flag byte has the keepout bit but
/// is not 2 is no keepout: the footprint is written, and it is said under
/// a footprint code.
#[test]
fn a_library_region_with_an_odd_keepout_flag_is_reported() {
    let mut odd = region(Layer::TOP_OVERLAY, "|KIND=0|", &square(0.0, 60.0, 5.0));
    odd.common.flags = 3;
    let (_, report) = written(with_regions("Four pads", vec![odd]));
    let items = report.items().iter();
    let flags: Vec<_> = items
        .filter(|i| i.code == "footprint.keepout_flag_unexpected")
        .map(|i| i.detail.clone())
        .collect();
    assert_eq!(flags, [serde_json::json!({ "kind": "region", "flags": 3 })]);
}

/// A keepout region refuses a library footprint, so whatever else it
/// carries (here a restriction property that is no number) gives way to
/// the refusal: no mask report.
#[test]
fn a_library_keepout_region_refuses_its_footprint_whatever_its_mask() {
    let mut keepout = region(
        Layer::TOP,
        "|KIND=0|KEEPOUTRESTRICTIONS=x|",
        &square(0.0, -60.0, 5.0),
    );
    keepout.common.keepout = true;
    let got = with_regions("Four pads", vec![keepout]);
    let codes: Vec<&str> = got.1.items().iter().map(|i| i.code).collect();
    assert!(
        !codes.iter().any(|c| c.contains("mask_unread")),
        "{codes:?}"
    );
    let why = refused(got, "Four pads");
    assert!(why.contains("keepout region(s) or fill(s)"), "{why}");
}

/// #80: a line on Mechanical 24 (read from its side id) is a layer graphic
/// on Signex's Mechanical24, not on Mechanical16.
#[test]
fn a_line_on_mechanical_24_keeps_its_layer() {
    let got = convert_with("Four pads", |f| {
        f.primitives.tracks.push(apcb::Track {
            common: Common {
                layer: Layer::mechanical_n(24),
                ..Default::default()
            },
            a: Pt::new(0.0, 80.0),
            b: Pt::new(40.0, 80.0),
            width: 5.0,
        });
    });
    let (fp, _) = written(got);
    let on = |name: &str| {
        (fp.layer_graphics.iter())
            .filter(|g| g.layer.as_str() == name)
            .count()
    };
    assert_eq!(on("Mechanical24"), 1, "{:?}", fp.layer_graphics);
    assert_eq!(on("Mechanical16"), 0);
}

/// #80: a line on Mechanical 33, past what Signex holds, is dropped with
/// its reason and the layer reported; it lands on no other layer.
#[test]
fn a_line_past_mechanical_32_is_dropped_not_moved() {
    let before = written(convert_with("Four pads", |_| {})).0.layer_graphics;
    let got = convert_with("Four pads", |f| {
        f.primitives.tracks.push(apcb::Track {
            common: Common {
                layer: Layer::mechanical_n(33),
                ..Default::default()
            },
            a: Pt::new(0.0, 80.0),
            b: Pt::new(40.0, 80.0),
            width: 5.0,
        });
    });
    let (fp, report) = written(got);
    assert_eq!(fp.layer_graphics, before);
    let codes = codes(&report);
    assert!(
        codes.contains(&"footprint.graphic_layer_unmapped"),
        "{codes:?}"
    );
    assert!(codes.contains(&"footprint.mechanical_beyond"), "{codes:?}");
    assert!(!codes.contains(&"layer.mechanical_beyond"), "{codes:?}");
}

/// #80 review: role before the cap. A layer past 32 the kind table makes
/// a courtyard is the footprint's courtyard, as Mechanical 1..32 are.
#[test]
fn a_courtyard_role_past_mechanical_32_is_the_courtyard() {
    let m40 = Layer::mechanical_n(40);
    let line = |a: (f64, f64), b: (f64, f64)| apcb::Track {
        common: Common {
            layer: m40,
            ..Default::default()
        },
        a: Pt::new(a.0, a.1),
        b: Pt::new(b.0, b.1),
        width: 5.0,
    };
    let mut lib = sample_lib();
    lib.layer_kinds.insert(m40, apcb::LayerKind::CourtyardTop);
    let f = lib
        .footprints
        .iter_mut()
        .find(|f| f.name == "Four pads")
        .unwrap();
    // A closed 2000 mil square on Mechanical 40, larger than anything the
    // footprint draws: the largest closed outline, so the courtyard.
    let corners = [
        (-1000.0, -1000.0),
        (1000.0, -1000.0),
        (1000.0, 1000.0),
        (-1000.0, 1000.0),
    ];
    for (a, b) in corners.iter().zip(corners.iter().cycle().skip(1)) {
        f.primitives.tracks.push(line(*a, *b));
    }
    let before = written(convert_lib(&sample_lib(), "Four pads")).0;
    let (fp, report) = written(convert_lib(&lib, "Four pads"));
    let codes = codes(&report);
    assert!(!codes.contains(&"footprint.mechanical_beyond"), "{codes:?}");
    assert!(
        !codes.contains(&"footprint.graphic_layer_unmapped"),
        "{codes:?}"
    );
    assert_eq!(fp.layer_graphics, before.layer_graphics);
    // The lines reached the courtyard: it is the square (25.4 mm a side
    // from the centre).
    assert_ne!(fp.courtyard.points, before.courtyard.points);
    assert_eq!(fp.courtyard.points.len(), 4, "{:?}", fp.courtyard.points);
    for p in &fp.courtyard.points {
        assert!((p[0].abs() - 25.4).abs() < 1e-6, "{p:?}");
        assert!((p[1].abs() - 25.4).abs() < 1e-6, "{p:?}");
    }
}

/// #82: Mid 31 (held by saved id) is copper: a line there refuses the
/// footprint, as copper lines do, and is drawn on no layer.
#[test]
fn a_line_on_mid_31_refuses_its_footprint() {
    let got = convert_with("Four pads", |f| {
        f.primitives
            .tracks
            .push(track_on(Layer(0x0100_0020), false));
    });
    let why = refused(got, "Four pads");
    assert!(why.contains("copper track(s)"), "{why}");
}

/// #82: a region on Mid 31 is inner copper, which a library footprint has
/// no layer stack for: refused.
#[test]
fn a_region_on_mid_31_refuses_its_footprint() {
    let r = region(Layer(0x0100_0020), "|KIND=0|", &square(0.0, -60.0, 5.0));
    let why = refused(with_regions("Four pads", vec![r]), "Four pads");
    assert!(why.contains("copper on an inner layer"), "{why}");
}

/// #84: a library of many footprints reports its pairs once, under its
/// name; a selection that keeps none of its footprints reports none.
#[test]
fn a_library_set_reports_its_pairs_once_by_name() {
    use signex_altium_convert::library::footprints_scoped;
    use signex_altium_convert::pad_joins::PadJoins;
    let lib = sample_lib();
    assert!(lib.footprints.len() >= 2);
    let ids: Vec<uuid::Uuid> = (0..lib.footprints.len() as u128)
        .map(uuid::Uuid::from_u128)
        .collect();
    let mut report = Report::default();
    footprints_scoped(&lib, "Simple", &ids, &PadJoins::default(), &mut report);
    let pairs: Vec<_> = (report.items().iter())
        .filter(|i| i.code == "layer.mechanical_pairs_not_carried")
        .collect();
    assert_eq!(pairs.len(), 1);
    assert_eq!(pairs[0].source, "Simple");
    assert!(
        pairs[0].message.starts_with("library Simple defines"),
        "{}",
        pairs[0].message
    );
    // Nothing kept: no pair report.
    let empty = PcbLib {
        footprints: Vec::new(),
        ..lib.clone()
    };
    let mut report = Report::default();
    footprints_scoped(&empty, "Simple", &[], &PadJoins::default(), &mut report);
    assert!(!codes(&report).contains(&"layer.mechanical_pairs_not_carried"));
}

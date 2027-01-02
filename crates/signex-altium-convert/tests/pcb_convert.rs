use altium_format::pcb::PcbDoc;
use signex_altium_convert::Report;
use signex_types::format::SnxPcb;
use signex_types::pcb::{PadShape, PadType, Point};
use signex_types::pcb_pad_mask::{MaskExpansionRule, MaskKind, MaskValue, PadMask};

fn sample(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/samples")
        .join(name)
}

/// The renderer's pad placement: origin + R(rotation) * M * local, where
/// M mirrors x on a bottom-side footprint.
fn pad_world(fp: &signex_types::pcb::Footprint, local: Point) -> Point {
    let local = if fp.layer == "BottomCopper" {
        Point::new(-local.x, local.y)
    } else {
        local
    };
    let (s, c) = fp.rotation.to_radians().sin_cos();
    Point::new(
        fp.position.x + local.x * c - local.y * s,
        fp.position.y + local.x * s + local.y * c,
    )
}

/// CSV coordinates are board-relative with Y up; the 60 x 40 mm board's
/// top edge is Y = 40.
fn csv_to_signex(x: f64, y: f64) -> Point {
    Point::new(x, 40.0 - y)
}

fn close(a: Point, b: Point) -> bool {
    (a.x - b.x).abs() < 1e-3 && (a.y - b.y).abs() < 1e-3
}

/// #82: every side layer id of the sample board names the layer its byte
/// does, so a wrong reading of the signal, Bottom or mechanical ids fails
/// here. The sample has nothing on a plane: it does not prove plane ids.
#[test]
fn the_sample_board_s_side_ids_agree_with_their_bytes() {
    let doc = PcbDoc::open(sample("simple.PcbDoc")).unwrap();
    let mut report = Report::default();
    signex_altium_convert::pcb::convert(&doc, &mut report).expect("converts");
    let disagree: Vec<&str> = (report.items().iter())
        .filter(|i| i.code == "layer.id_disagrees" || i.code == "layer.id_unknown")
        .map(|i| i.message.as_str())
        .collect();
    assert!(disagree.is_empty(), "{disagree:?}");
    // The check ran: the sample's items carry side ids.
    assert!(doc.primitives.tracks.iter().any(|t| t.common.layer_id != 0));
}

/// #86 (spec test 13): the sample board's stack comes from its V9 rows,
/// gives the copper order its legacy chain gives, with saved ids, and
/// notes no disagreement; its thickness comes from the rows.
#[test]
fn the_sample_stack_from_its_rows_matches_its_chain() {
    use altium_format::pcb::{Layer, StackFamily};
    let doc = PcbDoc::open(sample("simple.PcbDoc")).unwrap();
    let stack = &doc.board.stack;
    assert_eq!(stack.family, Some(StackFamily::V9));
    assert!(stack.notes.is_empty(), "{:?}", stack.notes);
    let copper: Vec<Layer> = doc.board.copper_stack.iter().map(|(l, _)| *l).collect();
    assert_eq!(copper, [Layer::TOP, Layer::BOTTOM]);
    let ids: Vec<u32> = (stack.rows.iter())
        .filter(|r| r.layer.is_some())
        .map(|r| r.layer_id)
        .collect();
    assert_eq!(ids, [0x0100_0001, 0x0100_FFFF]);
    let mut report = Report::default();
    let board = signex_altium_convert::pcb::convert(&doc, &mut report).expect("converts");
    let stackup = board.stackup.as_ref().expect("a stack from the rows");
    assert_eq!(stackup.copper_count(), 2);
    assert!((board.thickness - stackup.total_thickness_mm()).abs() < 1e-9);
    let codes: Vec<&str> = report.items().iter().map(|i| i.code).collect();
    assert!(!codes.contains(&"pcb.stack_note"), "{codes:?}");
    assert!(!codes.contains(&"pcb.stack_refused"), "{codes:?}");
}

#[test]
fn converted_board_round_trips_and_matches_the_object_list() {
    let doc = PcbDoc::open(sample("simple.PcbDoc")).unwrap();
    let mut report = Report::default();
    let board = signex_altium_convert::pcb::convert(&doc, &mut report).expect("converts");

    let text = SnxPcb::new(board).write_string().unwrap();
    // The designators keep their TrueType faces (Arial, Calibri; #203), the
    // highest need of the board, so it writes the face token, which also
    // holds the keepout content below.
    assert!(
        text.contains(signex_types::format::SNXPCB_FORMAT_FOOTPRINT_TEXT_FACES),
        "{}",
        text.lines().next().unwrap_or_default()
    );
    // The fiducial owns its keepout ring (#148), written as its own two
    // keepout tables in the file.
    let ring_tables = (text.lines())
        .filter(|l| l.starts_with("[[extras.footprints.") && l.ends_with(".keepouts]]"))
        .count();
    assert_eq!(ring_tables, 2, "the fiducial's keepout ring in the file");
    let board = SnxPcb::parse(&text).unwrap().board;

    assert_eq!(board.footprints.len(), 3);
    assert_eq!(board.vias.len(), 2);
    assert_eq!(board.nets.len(), 4);
    // Top Layer: 2 tracks, Bottom Layer: 1 track (Net1 everywhere).
    assert_eq!(board.segments.len(), 3);
    assert!(board.segments.iter().all(|s| s.net == 4));
    // The Net1 pour, plus the pour cutout of a polygon cutout inside a
    // placed footprint, the fiducial's (#58). The fiducial's keepout ring
    // on the top layer is the fiducial's own (#148), below.
    assert_eq!(board.zones.len(), 2);
    assert_eq!(
        board.zones.iter().filter(|z| z.fill_type == "pour").count(),
        1
    );
    // Its island removal round-trips (#3): the sample's pours set
    // REMOVEDEAD=FALSE, and the Net1 pour removes islands under
    // 279010000000.000384 internal units², the 1.8001 mm² simple.csv gives.
    let pour = board.zones.iter().find(|z| z.fill_type == "pour").unwrap();
    assert!(!pour.remove_dead_islands);
    // Parsed as the reader parses it: the literal is not an f64 exactly.
    let want = "279010000000.000384".parse::<f64>().unwrap() * 6.4516e-12;
    assert!(
        (pour.min_island_area - want).abs() < 1e-9,
        "{}",
        pour.min_island_area
    );
    assert!((pour.min_island_area - 1.8001).abs() < 1e-4);
    let cutout = |z: &&signex_types::pcb::Zone| z.is_pour_cutout() && z.layer == "TopCopper";
    assert_eq!(board.zones.iter().filter(cutout).count(), 1);
    assert_eq!(
        board
            .zones
            .iter()
            .filter(|z| z.fill_type == "keepout")
            .count(),
        0
    );
    // The ring: a keepout arc keeps copper clear along its line only, the
    // full circle two overlapping half rings (#3: a keepout has no holes),
    // on the top copper, a keepout of all copper, owned by the one part and
    // read back from the file.
    let owners: Vec<_> = (board.footprints.iter())
        .filter(|fp| !fp.keepouts.is_empty())
        .collect();
    assert_eq!(owners.len(), 1);
    let top = signex_types::format::parse_pcb_layer("TopCopper").unwrap();
    assert_eq!(owners[0].keepouts.len(), 2);
    for keepout in &owners[0].keepouts {
        assert_eq!(keepout.layers, [top]);
        assert_eq!(
            keepout.forbids,
            signex_types::sketch::attr::KeepoutKinds::ALL_COPPER
        );
    }

    // Outline: 60 x 40 mm with its top-left at the origin.
    let xs: Vec<f64> = board.outline.iter().map(|p| p.x).collect();
    let ys: Vec<f64> = board.outline.iter().map(|p| p.y).collect();
    assert_eq!(xs.iter().cloned().fold(f64::MAX, f64::min), 0.0);
    assert_eq!(xs.iter().cloned().fold(f64::MIN, f64::max), 60.0);
    assert_eq!(ys.iter().cloned().fold(f64::MIN, f64::max), 40.0);

    // Pad,,Top Layer,,Net1,,8,11 -- 1.85 mm rounded rectangle at 50 %.
    let tp = board
        .footprints
        .iter()
        .find(|f| f.footprint_id == "TPS180")
        .unwrap();
    let pad = &tp.pads[0];
    assert!(close(pad_world(tp, pad.position), csv_to_signex(8.0, 11.0)));
    assert_eq!(pad.shape, PadShape::RoundRect);
    assert_eq!(pad.roundrect_ratio, 0.25);
    assert_eq!(pad.pad_type, PadType::Smd);
    assert_eq!(pad.net.as_ref().unwrap().name, "Net1");

    // The object list: this pad's own solder mask -0.05 mm and paste
    // -100 mm (Manual), the capacitor's pads From Rule; the board's
    // rules, both scope All, are 0.1016 mm (4 mil) mask and 0 mm paste.
    assert_eq!(
        pad.mask,
        PadMask {
            solder: Some(MaskValue::Length { mm: -0.05 }),
            paste: Some(MaskValue::Length { mm: -100.0 }),
        }
    );
    assert_eq!(
        board.options.mask_expansion,
        MaskExpansionRule {
            solder: MaskValue::Length { mm: 0.1016 },
            paste: MaskValue::ZERO,
        }
    );

    // The capacitor's pads are turned 90 degrees in a 0 degree footprint:
    // 0.84 x 0.75 in the pad's frame, the turn its own rotation (#3: 270
    // on the Y-down board), so the long side runs along the board's y as
    // in the source.
    let cap = board
        .footprints
        .iter()
        .find(|f| f.footprint_id == "CAPC1608X09L")
        .unwrap();
    assert_eq!(cap.pads.len(), 2);
    for (num, x) in [("1", 7.275), ("2", 8.725)] {
        let p = cap.pads.iter().find(|p| p.number == num).unwrap();
        assert!(
            close(pad_world(cap, p.position), csv_to_signex(x, 21.0)),
            "pad {num}"
        );
        assert_eq!((p.size.x, p.size.y), (0.84, 0.75));
        assert_eq!(p.rotation, 270.0, "pad {num}");
        // The pad's x axis (its 0.84 side), turned by the pad and placed by
        // the part, is upright on the board.
        let (s, c) = p.rotation.to_radians().sin_cos();
        let tip = signex_types::pcb::Point::new(p.position.x + c, p.position.y + s);
        let (a, b) = (pad_world(cap, p.position), pad_world(cap, tip));
        assert!(
            (b.x - a.x).abs() < 1e-9 && (b.y - a.y).abs() > 0.99,
            "pad {num}"
        );
        assert!(p.mask.is_rule(), "pad {num}");
        assert_eq!(
            board.pad_mask_value(p, MaskKind::Solder),
            MaskValue::Length { mm: 0.1016 }
        );
    }
    // Silkscreen and courtyard lines belong to the footprint.
    assert!(cap.graphics.iter().any(|g| g.layer == "TopSilkscreen"));
    assert!(cap.graphics.iter().any(|g| g.layer == "TopCourtyard"));
    assert!(cap.graphics.iter().any(|g| g.layer == "TopFab"));

    // Via,,MultiLayer,,Net1,Free,18,15
    assert!(
        board
            .vias
            .iter()
            .any(|v| close(v.position, csv_to_signex(18.0, 15.0)))
    );
}

/// #84: the sample board's pairs land as Signex pairs: 13-14 is held, and
/// nothing is reported as not held.
#[test]
fn the_sample_boards_mechanical_pairs_are_carried() {
    let doc = PcbDoc::open(sample("simple.PcbDoc")).unwrap();
    let mut report = Report::default();
    let board = signex_altium_convert::pcb::convert(&doc, &mut report).expect("converts");
    let pairs: Vec<(u8, u8)> = board.options.mechanical_pairs.clone().into();
    assert_eq!(pairs, [(13, 14)]);
    assert!(
        !(report.items().iter()).any(|i| i.code == "layer.mechanical_pair_not_held"),
        "{:?}",
        report.items()
    );
}

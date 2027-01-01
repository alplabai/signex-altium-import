//! #193: the shape-based regions of `ShapeBasedRegions6/Data`, and the
//! region and pour keys a saved fill needs.

use super::*;
use crate::pcb::{Layer, Polygon, Region};

/// One corner as stored: arc flag, point, centre, radius (1/10000 mil)
/// and angles (degrees).
struct Stored {
    arc: bool,
    at: (i32, i32),
    center: (i32, i32),
    radius: i32,
    start: f64,
    end: f64,
}

fn line(x: i32, y: i32) -> Stored {
    Stored {
        arc: false,
        at: (x, y),
        center: (0, 0),
        radius: 0,
        start: 0.0,
        end: 0.0,
    }
}

/// A region record's content on the top layer, linked to pour 3, with
/// `params`, the stored corner count `corners.len() - 1`, then `corners`
/// and `holes` of (f64 x, f64 y) corners in 1/10000 mil.
fn content(params: &str, corners: &[Stored], holes: &[&[(f64, f64)]]) -> Vec<u8> {
    let mut b = vec![Layer::TOP.0 as u8, 0x04, 0];
    b.extend(u16::MAX.to_le_bytes()); // net: none
    b.extend(3u16.to_le_bytes()); // polygon 3
    b.extend(u16::MAX.to_le_bytes()); // component: none
    b.extend([0u8; 4]);
    b.push(0);
    b.extend((holes.len() as u16).to_le_bytes());
    b.extend([0u8; 2]);
    b.extend((params.len() as u32).to_le_bytes());
    b.extend(params.as_bytes());
    b.extend((corners.len() as u32 - 1).to_le_bytes());
    for c in corners {
        b.push(u8::from(c.arc));
        for v in [c.at.0, c.at.1, c.center.0, c.center.1, c.radius] {
            b.extend(v.to_le_bytes());
        }
        b.extend(c.start.to_le_bytes());
        b.extend(c.end.to_le_bytes());
    }
    for hole in holes {
        b.extend((hole.len() as u32).to_le_bytes());
        for (x, y) in hole.iter() {
            b.extend(x.to_le_bytes());
            b.extend(y.to_le_bytes());
        }
    }
    b
}

/// `content` as one record of type `ty` in a stream.
fn record(ty: u8, content: &[u8]) -> Vec<u8> {
    let mut out = vec![ty];
    out.extend((content.len() as u32).to_le_bytes());
    out.extend(content);
    out
}

const PIECE: &str = "|KIND=0|ISSHAPEBASED=TRUE|SUBPOLYINDEX=2|";

/// A 10 x 5 mil piece whose right side is a half circle, with one
/// triangular hole.
fn piece() -> Vec<u8> {
    let arc = Stored {
        arc: true,
        at: (100_000, 0),
        center: (100_000, 25_000),
        radius: 25_000,
        start: 270.0,
        end: 90.0,
    };
    let corners = [line(0, 0), arc, line(100_000, 50_000), line(0, 0)];
    let hole: &[(f64, f64)] = &[
        (10_000.0, 10_000.0),
        (20_000.0, 10_000.0),
        (15_000.0, 20_000.0),
    ];
    content(PIECE, &corners, &[hole])
}

#[test]
fn a_shape_based_record_reads_its_corners_arcs_and_holes_as_stored() {
    let read = shape_regions_read(Ok(Some(record(REGION_TYPE, &piece()))));
    assert!(!read.unread, "{:?}", read.error);
    let [r] = &read.regions[..] else {
        panic!("one region: {:?}", read.regions);
    };
    assert_eq!(r.common.layer, Layer::TOP);
    assert_eq!(r.common.polygon, Some(3));
    assert_eq!(r.common.net, None);
    assert_eq!(r.kind, 0);
    assert_eq!(r.stated_shape_based(), Some(true));
    assert_eq!(r.sub_polygon_index(), Some(2));
    // The stored count (3) plus one; the last closes the ring.
    assert_eq!(r.outline.len(), 4);
    assert_eq!(r.outline[0], ShapeCorner::default());
    assert_eq!(
        r.outline[1],
        ShapeCorner {
            is_arc: true,
            at: Pt::new(10.0, 0.0),
            center: Pt::new(10.0, 2.5),
            radius: 2.5,
            start: 270.0,
            end: 90.0,
        }
    );
    assert!(!r.outline[2].is_arc);
    assert_eq!(r.outline[2].at, Pt::new(10.0, 5.0));
    assert_eq!(r.outline[3].at, r.outline[0].at);
    assert!(!r.holes_unread && !r.outline_unread);
    assert_eq!(
        r.holes,
        [vec![
            Pt::new(1.0, 1.0),
            Pt::new(2.0, 1.0),
            Pt::new(1.5, 2.0)
        ]]
    );
    assert_eq!(r.trailing_bytes, 0);
}

#[test]
fn other_records_are_counted_and_a_zero_ends_the_stream() {
    let mut data = record(4, &[0u8; 8]);
    data.extend(record(REGION_TYPE, &piece()));
    data.push(0);
    data.extend(record(REGION_TYPE, &piece()));
    let read = shape_regions_read(Ok(Some(data)));
    assert!(!read.unread);
    // The track record, and the region after the 0 counted as one.
    assert_eq!(read.skipped, 2);
    assert_eq!(read.regions.len(), 1);
    // A 0 that ends the data leaves nothing to count.
    let mut ended = record(REGION_TYPE, &piece());
    ended.push(0);
    assert_eq!(shape_regions_read(Ok(Some(ended))).skipped, 0);
}

/// #193 review: an arc corner whose angle is not a finite number leaves
/// the outline unknown; the same on a straight corner does not (its angles
/// are not used), and the corners are kept as stored.
#[test]
fn an_arc_angle_that_is_no_number_leaves_the_outline_unknown() {
    let arc = |start: f64| Stored {
        arc: true,
        at: (100_000, 0),
        center: (100_000, 25_000),
        radius: 25_000,
        start,
        end: 90.0,
    };
    let of = |corner: Stored| {
        let corners = [line(0, 0), corner, line(0, 50_000), line(0, 0)];
        let data = record(REGION_TYPE, &content(PIECE, &corners, &[]));
        shape_regions_read(Ok(Some(data))).regions.remove(0)
    };
    let bad = of(arc(f64::NAN));
    assert!(bad.outline_unread);
    assert_eq!(bad.outline.len(), 4);
    assert!(bad.outline[1].start.is_nan());
    assert!(!of(arc(270.0)).outline_unread);
    let mut straight = arc(f64::NAN);
    straight.arc = false;
    assert!(!of(straight).outline_unread);
}

#[test]
fn a_record_cut_short_keeps_the_ones_before_it() {
    let mut data = record(REGION_TYPE, &piece());
    // Past the hole (52 bytes), into the last corner: the outline is cut.
    let cut = piece();
    data.extend(record(REGION_TYPE, &cut[..cut.len() - 80]));
    let read = shape_regions_read(Ok(Some(data)));
    assert!(read.unread);
    assert!(read.error.is_some());
    assert_eq!(read.regions.len(), 1);
}

#[test]
fn a_hole_that_does_not_read_leaves_the_holes_unknown() {
    let corners = [line(0, 0), line(100_000, 0), line(0, 100_000), line(0, 0)];
    let hole: &[(f64, f64)] = &[(f64::NAN, 0.0), (1.0, 1.0), (2.0, 0.0)];
    let data = record(REGION_TYPE, &content(PIECE, &corners, &[hole]));
    let read = shape_regions_read(Ok(Some(data)));
    assert!(!read.unread);
    assert!(read.regions[0].holes_unread);
    assert!(read.regions[0].holes.is_empty());
    assert_eq!(read.regions[0].outline.len(), 4);
    // Where the holes end is not known: no trailing bytes are counted.
    assert_eq!(read.regions[0].trailing_bytes, 0);
}

#[test]
fn no_stream_reads_no_regions() {
    assert_eq!(shape_regions_read(Ok(None)), ShapeRegions::default());
}

#[test]
fn a_regions_shape_based_flag_and_sub_polygon_index_read_as_stored() {
    let with = |p: &str| Region {
        params: Params::parse(p.as_bytes()),
        ..Default::default()
    };
    let twin = with("|ISSHAPEBASED=FALSE|SUBPOLYINDEX=0|");
    assert_eq!(twin.stated_shape_based(), Some(false));
    assert_eq!(twin.sub_polygon_index(), Some(0));
    let free = with("|KIND=0|SUBPOLYINDEX=-1|");
    assert_eq!(free.stated_shape_based(), None);
    assert_eq!(free.sub_polygon_index(), Some(-1));
    assert_eq!(with("|ISSHAPEBASED=TRUE|").stated_shape_based(), Some(true));
}

#[test]
fn a_pours_shelved_and_copper_invalidate_keys_read_as_stored() {
    let pour = |p: &str| Polygon {
        params: Params::parse(p.as_bytes()),
        ..Default::default()
    };
    let shelved = pour("|SHELVED=TRUE|COPPERINVALIDATE=FALSE|");
    assert!(shelved.is_shelved() && !shelved.copper_invalidated());
    let stale = pour("|SHELVED=FALSE|COPPERINVALIDATE=TRUE|");
    assert!(!stale.is_shelved() && stale.copper_invalidated());
    let plain = pour("|POLYGONTYPE=Polygon|");
    assert!(!plain.is_shelved() && !plain.copper_invalidated());
}

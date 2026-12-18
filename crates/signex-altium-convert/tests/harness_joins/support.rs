//! Small synthetic sheets, 10000 mil square, and the nets Signex makes of
//! converted ones. Records count in 10 mil.

use std::collections::HashMap;

use altium_format::sch::SchDoc;
use signex_altium_convert::Report;
use signex_altium_convert::sch::{PortScope, SchOptions, convert};
use signex_types::format::SnxSchematic;
use signex_types::schematic::{HarnessConnector, LabelType, Point, SchematicSheet};

const SHEET: &str = "|RECORD=31|UseCustomSheet=T|CustomX=1000|CustomY=1000|";

fn stream(records: &[&str]) -> Vec<u8> {
    let mut out = Vec::new();
    for rec in ["|HEADER=test|"].iter().chain(records) {
        let mut payload = rec.as_bytes().to_vec();
        payload.push(0);
        out.extend((payload.len() as u32).to_le_bytes());
        out.extend(payload);
    }
    out
}

/// A sheet of `main` records, and the harness records `additional`.
pub fn doc(main: &[&str], additional: &[&str]) -> SchDoc {
    let mut records = vec![SHEET];
    records.extend(main);
    SchDoc::from_streams(&stream(&records), Some(&stream(additional))).unwrap()
}

/// A `BUS` connector with entries A at (1000, 4950) and B at (1000, 4850), the
/// harness leaving right at (1600, 4900). It is additional record 0.
pub const CONNECTOR: [&str; 4] = [
    "|RECORD=215|Location.X=100|Location.Y=500|XSize=60|YSize=20|PrimaryConnectionPosition=10|HarnessConnectorSide=1|",
    "|RECORD=216|OwnerIndexAdditionalList=T|DistanceFromTop_Frac1=500000|Name=A|",
    "|RECORD=216|OwnerIndexAdditionalList=T|DistanceFromTop=1|DistanceFromTop_Frac1=500000|Name=B|",
    "|RECORD=217|OwnerIndexAdditionalList=T|Text=BUS|",
];
/// From the tip of [`CONNECTOR`] to (1700, 4900).
pub const LINE: &str = "|RECORD=218|LocationCount=2|X1=160|Y1=490|X2=170|Y2=490|";
/// The harness port P at the end of [`LINE`].
pub const PORT: &str = "|RECORD=18|Name=P|HarnessType=BUS|Location.X=170|Location.Y=490|Width=50|";
/// Signal wires from x = 800 to the entries.
pub const WIRE_A: &str = "|RECORD=27|LocationCount=2|X1=80|Y1=495|X2=100|Y2=495|";
pub const WIRE_B: &str = "|RECORD=27|LocationCount=2|X1=80|Y1=485|X2=100|Y2=485|";

/// [`CONNECTOR`] and [`LINE`], then `more`.
pub fn with_connector<'a>(more: &[&'a str]) -> Vec<&'a str> {
    [&CONNECTOR[..], &[LINE], more].concat()
}

pub fn flat() -> SchOptions {
    SchOptions {
        port_scope: PortScope::Global,
        ..Default::default()
    }
}

/// Converted, and through the native writer and parser, as a user gets it.
pub fn run(doc: &SchDoc, opts: &SchOptions) -> (SchematicSheet, Report) {
    let mut report = Report::default();
    let sheet = convert(doc, opts, &mut report);
    let text = SnxSchematic::new(sheet).write_string().unwrap();
    (SnxSchematic::parse(&text).unwrap().sheet, report)
}

/// As [`run`], for a sheet whose report does not matter.
pub fn sheet(doc: &SchDoc, opts: &SchOptions) -> SchematicSheet {
    run(doc, opts).0
}

pub fn at(x: f64, y: f64) -> Point {
    Point::new(x * 0.0254, (10000.0 - y) * 0.0254)
}

pub fn codes(report: &Report) -> Vec<&str> {
    report.items().iter().map(|i| i.code).collect()
}

/// The point of the entry called `name`.
pub fn entry(sheet: &SchematicSheet, name: &str) -> Point {
    let on = |c: &HarnessConnector| {
        let i = c.entries.iter().position(|e| e.name == name)?;
        Some(c.entry_point(i))
    };
    sheet.harness.connectors.iter().find_map(on).unwrap()
}

fn on_wire(p: Point, a: Point, b: Point) -> bool {
    let along = (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
    let inside = |v: f64, a: f64, b: f64| v > a.min(b) - 1e-6 && v < a.max(b) + 1e-6;
    along.abs() < 1e-6 && inside(p.x, a.x, b.x) && inside(p.y, a.y, b.y)
}

type Key = (usize, i64, i64);

/// The nets of the sheets of a flat project by the rules of signex-net: wires
/// join by their ends and at junctions, a label taps one wire, names join net
/// labels on a sheet and global labels everywhere. Harness joins are left out.
pub struct Nets {
    parent: HashMap<String, String>,
}

impl Nets {
    pub fn of(sheets: &[&SchematicSheet]) -> Self {
        let mut nets = Self {
            parent: HashMap::new(),
        };
        for (n, sheet) in sheets.iter().enumerate() {
            for w in &sheet.wires {
                nets.join(point(n, w.start), point(n, w.end));
            }
            for j in &sheet.junctions {
                for w in &sheet.wires {
                    if on_wire(j.position, w.start, w.end) {
                        nets.join(point(n, j.position), point(n, w.start));
                    }
                }
            }
            for l in &sheet.labels {
                let global = l.label_type == LabelType::Global;
                if !global && l.label_type != LabelType::Net {
                    continue;
                }
                let p = l.position;
                let ends = |w: &&signex_types::schematic::Wire| {
                    w.start.um_key() == p.um_key() || w.end.um_key() == p.um_key()
                };
                if !sheet.wires.iter().any(|w| ends(&w)) {
                    let wires = sheet.wires.iter();
                    let on = wires.filter(|w| on_wire(p, w.start, w.end));
                    let first = on.min_by_key(|w| {
                        let (a, b) = (w.start.um_key(), w.end.um_key());
                        (a.min(b), a.max(b))
                    });
                    if let Some(w) = first {
                        nets.join(point(n, p), point(n, w.start));
                    }
                }
                nets.join(point(n, p), format!("{n}:{}", l.text));
                if global {
                    nets.join(point(n, p), format!("*:{}", l.text));
                }
            }
        }
        nets
    }

    fn root(&self, mut node: String) -> String {
        while let Some(up) = self.parent.get(&node) {
            node = up.clone();
        }
        node
    }

    fn join(&mut self, a: String, b: String) {
        let (a, b) = (self.root(a), self.root(b));
        if a != b {
            self.parent.insert(a, b);
        }
    }

    /// Whether the points `a` and `b`, each on its sheet, are one net.
    pub fn joined(&self, a: (usize, Point), b: (usize, Point)) -> bool {
        self.root(point(a.0, a.1)) == self.root(point(b.0, b.1))
    }
}

fn point(sheet: usize, p: Point) -> String {
    let key: Key = (sheet, p.um_key().0, p.um_key().1);
    format!("{key:?}")
}

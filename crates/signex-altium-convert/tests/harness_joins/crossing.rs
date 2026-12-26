//! Harness lines that run over other objects.

use signex_altium_convert::sch::SchOptions;
use signex_types::schematic::{Point, SchematicSheet};

use crate::support::*;

/// Whether the contact at `p` has the zero-length wire that joins it.
fn bridged(sheet: &SchematicSheet, p: Point) -> bool {
    let key = p.um_key();
    let mut wires = sheet.wires.iter();
    wires.any(|w| w.start.um_key() == key && w.end.um_key() == key)
}

#[test]
fn a_contact_under_a_harness_line_stays_connected() {
    // A net label on an ordinary port, with a harness line passing over them.
    let main = [
        "|RECORD=25|Location.X=300|Location.Y=700|Text=N|",
        "|RECORD=18|Name=X|Location.X=300|Location.Y=700|Width=50|",
    ];
    let over = "|RECORD=218|LocationCount=2|X1=300|Y1=750|X2=300|Y2=650|";
    for additional in [&[][..], &[over]] {
        let out = sheet(&doc(&main, additional), &SchOptions::default());
        assert!(bridged(&out, at(3000.0, 7000.0)), "{additional:?}");
    }
}

#[test]
fn harness_contacts_get_no_signal_wire() {
    let symbol = "|RECORD=15|UniqueID=SH1|Location.X=170|Location.Y=500|XSize=50|YSize=50|";
    let pin = "|RECORD=16|OwnerIndex=2|Name=P|DistanceFromTop=1|HarnessType=BUS|";
    // Port and sheet entry on the end of the line, and a nested connector
    // whose entry goes on as the harness.
    let nested = [
        "|RECORD=215|Location.X=170|Location.Y=500|XSize=60|YSize=20|PrimaryConnectionPosition=10|HarnessConnectorSide=1|",
        "|RECORD=216|OwnerIndexAdditionalList=T|OwnerIndex=5|DistanceFromTop=1|Name=X|",
        "|RECORD=217|OwnerIndexAdditionalList=T|OwnerIndex=5|Text=UP|",
    ];
    let d = doc(&[PORT, symbol, pin], &with_connector(&nested));
    let out = sheet(&d, &SchOptions::default());
    assert!(!bridged(&out, at(1700.0, 4900.0)));
}

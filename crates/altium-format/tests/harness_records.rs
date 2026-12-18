//! Signal harness records over small synthetic streams.

use altium_format::sch::{Pt, SchDoc};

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

const CONNECTOR: &str = "|RECORD=215|Location.X=100|Location.Y=500|XSize=60|YSize=20|PrimaryConnectionPosition=10|HarnessConnectorSide=1|";

#[test]
fn owners_count_in_the_additional_list_and_index_zero_is_left_out() {
    // Main record 0 and 1 are the sheet and a component: an entry that
    // counted in that list would land on neither connector.
    let main = stream(&["|RECORD=31|", "|RECORD=1|LibReference=X|"]);
    let extra = stream(&[
        CONNECTOR,
        "|RECORD=216|OwnerIndexAdditionalList=T|DistanceFromTop_Frac1=500000|Name=A|",
        "|RECORD=217|OwnerIndexAdditionalList=T|Text=BUS|",
        "|RECORD=215|Location.X=300|Location.Y=500|XSize=40|YSize=10|PrimaryConnectionPosition=5|",
        "|RECORD=216|OwnerIndexAdditionalList=T|OwnerIndex=3|DistanceFromTop=1|DistanceFromTop_Frac1=250000|Name=B|HarnessType=SUB|",
        "|RECORD=218|LocationCount=2|X1=160|Y1=490|X2=200|Y2=490|",
    ]);
    let doc = SchDoc::from_streams(&main, Some(&extra)).unwrap();
    let h = &doc.harness;
    assert_eq!(h.connectors.len(), 2);
    let (right, left) = (&h.connectors[0], &h.connectors[1]);
    assert_eq!(right.harness_type, "BUS");
    assert_eq!(right.entries[0].distance, 50.0);
    assert_eq!(
        right.entry_point(&right.entries[0]),
        Pt::new(1000.0, 4950.0)
    );
    assert_eq!(right.tip(), Pt::new(1600.0, 4900.0));

    assert_eq!(left.side, 0);
    assert_eq!(left.entries[0].distance, 125.0);
    assert_eq!(left.entries[0].harness_type.as_deref(), Some("SUB"));
    assert_eq!(left.entry_point(&left.entries[0]), Pt::new(3400.0, 4875.0));
    assert_eq!(left.tip(), Pt::new(3000.0, 4950.0));

    assert_eq!(
        h.wires,
        [vec![Pt::new(1600.0, 4900.0), Pt::new(2000.0, 4900.0)]]
    );
    assert!(doc.skipped.is_empty(), "{:?}", doc.skipped);
}

#[test]
fn a_main_record_owned_by_the_additional_list_stays_off_the_component() {
    let main = stream(&[
        "|RECORD=1|LibReference=X|",
        "|RECORD=41|OwnerIndexAdditionalList=T|OwnerIndex=0|Name=N|Text=V|",
    ]);
    let doc = SchDoc::from_streams(&main, None).unwrap();
    assert!(doc.components[0].parameters.is_empty());
    assert_eq!(doc.skipped.get(&41), Some(&1));
}

#[test]
fn types_and_half_steps_of_ports_and_sheet_entries() {
    let main = stream(&[
        "|RECORD=31|",
        "|RECORD=15|Location.X=100|Location.Y=500|XSize=50|YSize=50|",
        "|RECORD=16|OwnerIndex=1|Name=P|DistanceFromTop=2|DistanceFromTop_Frac1=500000|HarnessType=BUS|",
        "|RECORD=18|Name=P|HarnessType=BUS|",
        "|RECORD=18|Name=Q|",
    ]);
    let doc = SchDoc::from_stream(&main).unwrap();
    let e = &doc.sheet_symbols[0].entries[0];
    assert_eq!(e.harness_type.as_deref(), Some("BUS"));
    assert_eq!(e.distance, 250.0);
    assert_eq!(doc.ports[0].harness_type.as_deref(), Some("BUS"));
    assert_eq!(doc.ports[1].harness_type, None);
}

#[test]
fn malformed_records_are_counted_and_never_panic() {
    let main = stream(&["|RECORD=31|"]);
    let extra = stream(&[
        "|RECORD=215|HarnessConnectorSide=-7|XSize=x|PrimaryConnectionPosition=9223372036854775807|",
        "|RECORD=216|OwnerIndexAdditionalList=T|OwnerIndex=-1|Name=A|",
        "|RECORD=216|OwnerIndexAdditionalList=T|OwnerIndex=99|Name=A|",
        "|RECORD=216|Name=no owner|",
        "|RECORD=217|OwnerIndexAdditionalList=T|OwnerIndex=1|Text=T|",
        "|RECORD=218|LocationCount=9223372036854775807|X1=1|",
        "|RECORD=218|",
        "|RECORD=225|",
        "|garbage|",
    ]);
    let doc = SchDoc::from_streams(&main, Some(&extra)).unwrap();
    assert_eq!(doc.harness.connectors.len(), 1);
    assert!(doc.harness.connectors[0].entries.is_empty());
    assert_eq!(doc.skipped.get(&216), Some(&3));
    assert_eq!(doc.skipped.get(&217), Some(&1));
    assert_eq!(doc.skipped.get(&218), Some(&1));
    assert_eq!(doc.skipped.get(&225), Some(&1));

    // A cut stream costs the harnesses, not the sheet.
    let cut = &extra[..extra.len() - 3];
    let doc = SchDoc::from_streams(&main, Some(cut)).unwrap();
    assert!(doc.harness.is_empty());
    assert!(doc.additional_unreadable.is_some());
}

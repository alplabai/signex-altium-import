//! An entry joined to something other than a wire or a pin.

use crate::support::*;

#[test]
fn a_contact_without_a_wire_is_a_net() {
    let symbol = "|RECORD=15|UniqueID=SH1|Location.X=50|Location.Y=500|XSize=50|YSize=50|";
    let on_a = [
        vec!["|RECORD=25|Location.X=100|Location.Y=495|Text=N|"],
        vec!["|RECORD=18|Name=N|Location.X=100|Location.Y=495|Width=50|"],
        vec![
            symbol,
            "|RECORD=16|OwnerIndex=2|Name=N|Side=1|DistanceFromTop_Frac1=500000|",
        ],
    ];
    for contact in on_a {
        let d = doc(&[&[PORT], &contact[..]].concat(), &with_connector(&[]));
        let out = sheet(&d, &flat());
        let label = out.labels.iter().find(|l| l.text == "P.A");
        let label = label.unwrap_or_else(|| panic!("no name for {contact:?}"));
        let joined = Nets::of(&[&out]).joined((0, label.position), (0, entry(&out, "A")));
        assert!(joined, "{contact:?}");
        // Nothing touches B.
        assert!(out.labels.iter().all(|l| l.text != "P.B"));
    }
}

#[test]
fn an_entry_on_another_connectors_entry_is_a_net() {
    let other = [
        "|RECORD=215|Location.X=40|Location.Y=500|XSize=60|YSize=20|PrimaryConnectionPosition=10|",
        "|RECORD=216|OwnerIndexAdditionalList=T|OwnerIndex=5|DistanceFromTop_Frac1=500000|Name=C|",
        "|RECORD=217|OwnerIndexAdditionalList=T|OwnerIndex=5|Text=UP|",
    ];
    let out = sheet(&doc(&[PORT], &with_connector(&other)), &flat());
    assert!(out.labels.iter().any(|l| l.text == "P.A"));
    assert!(out.labels.iter().all(|l| l.text != "P.B"));
}

#[test]
fn a_label_on_the_entry_itself_becomes_the_global_one() {
    let label = "|RECORD=25|Location.X=100|Location.Y=495|Text=P.A|";
    let out = sheet(&doc(&[PORT, label], &with_connector(&[])), &flat());
    assert_eq!(out.labels.iter().filter(|l| l.text == "P.A").count(), 1);
}

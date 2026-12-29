//! An entry joined to something other than a wire or a pin.

use signex_types::schematic::LabelType;

use crate::support::*;

/// #119: an entry on a net label, a port or a sheet entry gets no signal
/// label on a flat design; Signex joins the signal by the entry path.
#[test]
fn a_contact_without_a_wire_gets_no_signal_label() {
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
        let added = out.labels.iter().filter(|l| l.text.starts_with("P."));
        assert_eq!(added.count(), 0, "{contact:?}");
        // The contact at (1000, 4950) is on A's net, and nothing touches B.
        let nets = Nets::of(&[&out]);
        let contact_at = (0, at(1000.0, 4950.0));
        assert!(
            nets.joined((0, entry(&out, "A")), contact_at),
            "{contact:?}"
        );
        assert!(
            !nets.joined((0, entry(&out, "B")), contact_at),
            "{contact:?}"
        );
    }
}

#[test]
fn an_entry_on_another_connectors_entry_gets_no_signal_label() {
    let other = [
        "|RECORD=215|Location.X=40|Location.Y=500|XSize=60|YSize=20|PrimaryConnectionPosition=10|",
        "|RECORD=216|OwnerIndexAdditionalList=T|OwnerIndex=5|DistanceFromTop_Frac1=500000|Name=C|",
        "|RECORD=217|OwnerIndexAdditionalList=T|OwnerIndex=5|Text=UP|",
    ];
    let out = sheet(&doc(&[PORT], &with_connector(&other)), &flat());
    let texts: Vec<&str> = out.labels.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(texts, ["P"]);
}

/// #119: a net label on the entry itself stays the one net label there.
#[test]
fn a_label_on_the_entry_itself_stays_a_net_label() {
    let label = "|RECORD=25|Location.X=100|Location.Y=495|Text=P.A|";
    let out = sheet(&doc(&[PORT, label], &with_connector(&[])), &flat());
    let named: Vec<_> = out.labels.iter().filter(|l| l.text == "P.A").collect();
    assert_eq!(named.len(), 1);
    assert_eq!(named[0].label_type, LabelType::Net);
}

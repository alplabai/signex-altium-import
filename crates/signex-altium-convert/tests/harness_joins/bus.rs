//! A bus on a connector's entry.

use signex_altium_convert::sch::SchOptions;

use crate::support::*;

#[test]
fn a_bus_on_an_entry_is_reported() {
    let bus = "|RECORD=26|LocationCount=2|X1=80|Y1=495|X2=100|Y2=495|";
    let d = doc(&[PORT, bus, WIRE_B], &with_connector(&[]));
    for opts in [SchOptions::default(), flat()] {
        let (_, report) = run(&d, &opts);
        let lost: Vec<_> = report
            .items()
            .iter()
            .filter(|i| i.code == "sch.harness_bus_dropped")
            .collect();
        assert_eq!(lost.len(), 1);
        assert_eq!(lost[0].detail["harness"], "BUS");
        assert_eq!(lost[0].detail["entry"], "A");
    }
}

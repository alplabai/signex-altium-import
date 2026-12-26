//! #84: mechanical layer pairs from the header.

use super::*;

fn pairs(text: &str) -> MechPairs {
    mechanical_pairs(&Params::parse(text.as_bytes()))
}

#[test]
fn pairs_mix_the_1_to_16_and_17_up_ranges() {
    let got = pairs(
        "|MECHPAIR0L1=MECHANICAL20|MECHPAIR0L2=MECHANICAL4|\
         MECHPAIR1L1=MECHANICAL24|MECHPAIR1L2=MECHANICAL25|\
         MECHPAIR2L1=MECHANICAL2|MECHPAIR2L2=MECHANICAL3|",
    );
    assert_eq!(got.pairs, [(20, 4), (24, 25), (2, 3)]);
    assert!(got.unread.is_empty());
}

#[test]
fn a_pair_is_read_by_its_index_not_its_order() {
    let got = pairs(
        "|MECHPAIR10L2=MECHANICAL40|MECHPAIR3L1=MECHANICAL1|MECHPAIR3L2=MECHANICAL33|MECHPAIR10L1=MECHANICAL5|",
    );
    assert_eq!(got.pairs, [(1, 33), (5, 40)]);
}

#[test]
fn a_malformed_pair_is_skipped_and_kept_as_unread() {
    let got = pairs(
        "|MECHPAIR0L1=MECHANICAL1|MECHPAIR0L2=TOPOVERLAY|\
         MECHPAIR1L1=MECHANICAL7|\
         MECHPAIR2L1=MECHANICAL8|MECHPAIR2L2=MECHANICAL9|",
    );
    assert_eq!(got.pairs, [(8, 9)]);
    let unread: Vec<u32> = got.unread.iter().map(|(k, _)| *k).collect();
    assert_eq!(unread, [0, 1]);
    assert!(got.unread[0].1.contains("TOPOVERLAY"), "{:?}", got.unread);
}

#[test]
fn no_pairs_is_empty() {
    let got = pairs("|LAYER57NAME=Mechanical 1|MECHPAIRS=x|");
    assert!(got.is_empty());
}

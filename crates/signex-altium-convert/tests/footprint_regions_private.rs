//! Footprint regions of the private corpus (pool only): skipped unless
//! `ALP_PRIVATE_DB_DIR` names the checkout, whose `Footprints` folder holds
//! the `.PcbLib` files. Counts only are printed; nothing derived from the
//! files is committed.

use std::collections::BTreeMap;

use altium_format::pcb::PcbLib;
use signex_altium_convert::Report;
use signex_altium_convert::library::footprint_file;

#[test]
fn every_corpus_footprint_is_written_or_refused_with_its_reasons() {
    let Some(dir) = std::env::var_os("ALP_PRIVATE_DB_DIR") else {
        eprintln!("ALP_PRIVATE_DB_DIR is unset; skipping");
        return;
    };
    let dir = std::path::PathBuf::from(dir).join("Footprints");
    let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    let (mut linked, mut libraries, mut source, mut written) = (0, 0, 0, 0);
    for path in std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()) {
        if !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("pcblib"))
        {
            continue;
        }
        let lib = PcbLib::open(&path).unwrap();
        linked += lib
            .footprints
            .iter()
            .flat_map(|f| &f.primitives.regions)
            .filter(|r| matches!(r.pad_record(), Ok(Some(_))))
            .count();
        let mut report = Report::default();
        let file = footprint_file(&lib, "corpus", &mut report);
        let refused = report
            .items()
            .iter()
            .filter(|i| i.code == "footprint.not_written")
            .count();
        // Every footprint is written or refused, never both, never neither.
        if refused < lib.footprints.len() {
            assert_eq!(file.footprints.len() + refused, lib.footprints.len());
        }
        source += lib.footprints.len();
        written += lib.footprints.len() - refused;
        for item in report.items() {
            assert!(
                !item.message.contains("custom pad shape"),
                "library #{libraries}: {}",
                item.code
            );
            // A PADINDEX always names a pad of its footprint.
            assert!(
                !item.message.contains("which is no pad"),
                "library #{libraries}"
            );
            *counts.entry(item.code).or_default() += 1;
        }
        libraries += 1;
    }
    assert!(
        libraries > 0,
        "no .PcbLib under the corpus Footprints folder"
    );
    eprintln!(
        "{libraries} libraries, {source} footprints, {written} written, {linked} regions linked to a pad"
    );
    for (code, n) in &counts {
        eprintln!("{code}: {n}");
    }
}

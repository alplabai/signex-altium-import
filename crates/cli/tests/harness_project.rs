//! A project's `.Harness` files reach the project file.

mod common;
use common::{Tmp, run, sample};
use std::ffi::OsStr;

#[test]
fn harness_definitions_are_saved_in_the_project() {
    let dir = Tmp::new();
    let src = dir.0.join("src");
    std::fs::create_dir(&src).unwrap();
    std::fs::copy(sample("simple.SchDoc"), src.join("Main.SchDoc")).unwrap();
    // One file the project lists, one only beside its sheet, one missing, and
    // one over the size limit.
    let large = vec![b' '; 4 * 1024 * 1024 + 1];
    std::fs::write(src.join("Large.Harness"), large).unwrap();
    std::fs::write(src.join("Listed.Harness"), "BUS_A=CLK,DATA\r\n").unwrap();
    std::fs::write(src.join("Main.Harness"), "BUS_B=X\r\n").unwrap();
    std::fs::write(
        src.join("P.PrjPcb"),
        "[Document1]\r\nDocumentPath=Main.SchDoc\r\n\
         [Document2]\r\nDocumentPath=Listed.Harness\r\n\
         [Document3]\r\nDocumentPath=Gone.Harness\r\n\
         [Document4]\r\nDocumentPath=Large.Harness\r\n",
    )
    .unwrap();
    let out = dir.0.join("out");
    let o = run(&[
        src.join("P.PrjPcb").as_os_str(),
        OsStr::new("-o"),
        out.as_os_str(),
        OsStr::new("--json"),
    ]);
    let stdout = String::from_utf8(o.stdout).unwrap();
    assert_eq!(o.status.code(), Some(0), "{stdout}");
    assert!(
        stdout.contains("Gone.Harness: harness definitions not read"),
        "{stdout}"
    );
    let refused = "Large.Harness: harness definitions not read: larger than 4 MiB";
    assert!(stdout.contains(refused), "{stdout}");

    let project = signex_types::project::parse_project(&out.join("P.snxprj")).unwrap();
    let defs = &project.schematic_design.harness_definitions;
    let names: Vec<&str> = defs.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, ["BUS_A", "BUS_B"]);
    assert_eq!(defs[0].entry_names(), ["CLK", "DATA"]);
}

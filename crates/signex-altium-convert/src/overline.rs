//! Overlined names (#30). The source bars a character with a backslash
//! after it: `E\N\` shows `EN`, both barred. Every backslash is dropped, a
//! leading one bars nothing, and a doubled one bars the same character
//! again. Signex writes an overbar as `_~text~_`. Names keep their
//! backslashes in the source's nets, and Signex joins nets by the written
//! text, so one conversion serves every kind of name. Rules:
//! `docs/CONVERSION.md`, "Overlined names".

use std::collections::{BTreeMap, BTreeSet};

use altium_format::sch::SchDoc;
use signex_types::markup::{RichSegment, parse_signex_markup};

use crate::report::Report;

/// The characters Signex markup reads `\X` as a literal of.
const SIGILS: &[char] = &['*', '~', '^', '_', '\\', '[', ']', '(', ')'];

/// The characters `text` shows, each with whether it is barred.
fn shown(text: &str) -> Vec<(char, bool)> {
    let mut out: Vec<(char, bool)> = Vec::new();
    for c in text.chars() {
        if c == '\\' {
            if let Some(last) = out.last_mut() {
                last.1 = true;
            }
        } else {
            out.push((c, false));
        }
    }
    out
}

/// Runs of characters that are all barred or all plain, in order.
fn runs(chars: &[(char, bool)]) -> Vec<(String, bool)> {
    let mut out: Vec<(String, bool)> = Vec::new();
    for &(c, barred) in chars {
        match out.last_mut() {
            Some((run, b)) if *b == barred => run.push(c),
            _ => out.push((c.to_string(), barred)),
        }
    }
    out
}

/// `runs` as markup; with `escape`, every sigil is written `\X`.
fn markup(runs: &[(String, bool)], escape: bool) -> String {
    let mut out = String::new();
    for (run, barred) in runs {
        let mut text = String::new();
        for c in run.chars() {
            if escape && SIGILS.contains(&c) {
                text.push('\\');
            }
            text.push(c);
        }
        if *barred {
            out.push_str("_~");
            out.push_str(&text);
            out.push_str("~_");
        } else {
            out.push_str(&text);
        }
    }
    out
}

/// The segments Signex should read: plain runs and overbars.
fn wanted(runs: &[(String, bool)]) -> Vec<RichSegment> {
    let to = |(run, barred): &(String, bool)| {
        if *barred {
            RichSegment::Overbar(run.clone())
        } else {
            RichSegment::Normal(run.clone())
        }
    };
    runs.iter().map(to).collect()
}

/// `chars` in Signex markup: unescaped where the markup reads it back
/// exactly, as the plain characters mostly are; else every sigil escaped.
fn written(chars: &[(char, bool)]) -> String {
    let runs = runs(chars);
    let plain = markup(&runs, false);
    if parse_signex_markup(&plain) == wanted(&runs) {
        return plain;
    }
    markup(&runs, true)
}

/// The barred characters of `text`, or `None` where it is kept as it is:
/// no backslash (unchanged), or nothing but spaces would be left.
fn convert(text: &str) -> Option<Vec<(char, bool)>> {
    if !text.contains('\\') {
        return None;
    }
    let chars = shown(text);
    (!chars.iter().all(|(c, _)| c.is_whitespace())).then_some(chars)
}

/// `text` split into its outer whitespace and the rest.
fn outer(text: &str) -> (&str, &str, &str) {
    let core = text.trim();
    let lead = &text[..text.len() - text.trim_start().len()];
    let tail = &text[text.trim_end().len()..];
    (lead, core, tail)
}

/// The characters `text` shows as a name: its trimmed core converted, the
/// outer whitespace plain; a name kept as it is, all plain.
fn name_chars(text: &str) -> Vec<(char, bool)> {
    let (lead, core, tail) = outer(text);
    let plain = |s: &str| s.chars().map(|c| (c, false)).collect::<Vec<_>>();
    let Some(core) = convert(core) else {
        return plain(text);
    };
    [plain(lead), core, plain(tail)].concat()
}

/// The name `text` is written as: its trimmed core with overbars in Signex
/// markup, else `text`.
pub(crate) fn name(text: &str) -> String {
    let (lead, core, tail) = outer(text);
    match convert(core) {
        Some(chars) => format!("{lead}{}{tail}", written(&chars)),
        None => text.to_string(),
    }
}

/// `parts` written and joined with `.` (a harness signal's `PORT.ENTRY`):
/// each part read as a name on its own, and the joined text checked as a
/// whole, so markup across a `.` reads back too. With no backslash, the
/// parts are joined as they are.
pub(crate) fn join(parts: &[&str]) -> String {
    if !parts.iter().any(|p| p.contains('\\')) {
        return parts.join(".");
    }
    let mut chars: Vec<(char, bool)> = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        if i > 0 {
            chars.push(('.', false));
        }
        chars.extend(name_chars(part));
    }
    written(&chars)
}

/// Report the names of `doc` that join nets: two source names written as
/// one, and a name kept as it is because only spaces would be left.
pub(crate) fn report(doc: &SchDoc, report: &mut Report) {
    let labels = doc.net_labels.iter().map(|l| l.text.as_str());
    let ports = doc.ports.iter().map(|p| p.name.as_str());
    let power = doc.power_ports.iter().map(|p| p.text.as_str());
    let entries = doc.sheet_symbols.iter().flat_map(|s| &s.entries);
    let entries = entries.map(|e| e.name.as_str());
    let nets = labels.chain(ports).chain(power).chain(entries);
    let nets: Vec<&str> = nets.map(str::trim).collect();
    // Harness entries name signals of their own harness only.
    let mut harnesses: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for c in &doc.harness.connectors {
        let names = c.entries.iter().map(|e| e.name.trim());
        harnesses
            .entry(c.harness_type.as_str())
            .or_default()
            .extend(names);
    }
    for &source in nets.iter().chain(harnesses.values().flatten()) {
        if source.contains('\\') && convert(source).is_none() {
            report.warn_detail(
                "sch.overline_kept",
                format!(
                    "name {source} kept as written: without its backslashes only spaces are left"
                ),
                serde_json::json!({ "text": source }),
            );
        }
    }
    report_joined("sch.overline_names_joined", None, nets, report);
    for (harness, names) in harnesses {
        report_joined("sch.overline_names_joined", Some(harness), names, report);
    }
}

/// Report the nets of board `doc` whose names are one name when written.
pub(crate) fn report_board(doc: &altium_format::pcb::PcbDoc, report: &mut Report) {
    let nets = doc.nets.iter().map(|n| n.as_str());
    report_joined("pcb.overline_names_joined", None, nets, report);
}

/// Report under `code` each group of `names` (source names) that are one
/// name when written, so Signex joins what the source keeps apart;
/// `harness` names the harness when the names are its entries.
pub(crate) fn report_joined<'a>(
    code: &'static str,
    harness: Option<&str>,
    names: impl IntoIterator<Item = &'a str>,
    report: &mut Report,
) {
    let mut by_written: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
    for source in names {
        by_written.entry(name(source)).or_default().insert(source);
    }
    for (as_written, names) in by_written.iter().filter(|(_, n)| n.len() > 1) {
        let names: Vec<&str> = names.iter().copied().collect();
        let mut detail = serde_json::json!({ "written": as_written, "names": names });
        if let Some(h) = harness {
            detail["harness"] = h.into();
        }
        report.warn_detail(
            code,
            format!(
                "names {} are all written {as_written}, so Signex joins nets the source keeps apart",
                names.join(", ")
            ),
            detail,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The characters Signex reads from `written`, each with its overbar.
    fn read(written: &str) -> Vec<(char, bool)> {
        let mut out = Vec::new();
        for segment in parse_signex_markup(written) {
            let (text, barred) = match segment {
                RichSegment::Normal(t) => (t, false),
                RichSegment::Overbar(t) => (t, true),
                other => panic!("{written}: {other:?}"),
            };
            out.extend(text.chars().map(|c| (c, barred)));
        }
        out
    }

    #[test]
    fn backslashes_become_overbars() {
        for (source, written) in [
            ("E\\N\\", "_~EN~_"),
            ("OUT_E\\N\\", "OUT__~EN~_"),
            ("\\C\\S\\", "_~CS~_"),
            ("\\W\\P\\ (IO2)", "_~WP~_ (IO2)"),
            ("R\\S\\T\\\\", "_~RST~_"),
            ("A\\B\\C", "_~AB~_C"),
            ("A\\BC\\D", "_~A~_B_~C~_D"),
            ("P\\M\\I\\C\\_\\I\\R\\Q\\_\\N\\\\", "_~PMIC_IRQ_N~_"),
            (
                "PE_14/E\\M\\C\\_\\D\\Y\\C\\S\\3\\/GPIO7[14]",
                "PE_14/_~EMC_DYCS3~_/GPIO7[14]",
            ),
        ] {
            assert_eq!(name(source), written, "{source}");
            assert_eq!(read(written), shown(source), "{source}");
        }
    }

    /// Whatever the characters, the markup reads back exactly the source's,
    /// barred where the source bars them.
    #[test]
    fn markup_characters_read_back_as_written() {
        for source in [
            "*E\\N\\", "E\\N\\*", "a~b\\c", "^X\\^", "[A\\](B)", "x\\~_y", "\\_\\~",
        ] {
            assert_eq!(read(&name(source)), shown(source), "{source}");
        }
    }

    #[test]
    fn names_without_a_backslash_are_unchanged() {
        for source in ["RESET", "~RESET", "A*B", ""] {
            assert_eq!(name(source), source);
        }
        // Only spaces would be left: kept.
        assert_eq!(name(" \\ \\"), " \\ \\");
    }

    /// The trimmed name is converted; outer whitespace stays, plain, so
    /// ` \E\` and `\E\` are one name once trimmed.
    #[test]
    fn outer_whitespace_is_kept_plain() {
        assert_eq!(name(" \\E\\"), " _~E~_");
        assert_eq!(name(" \\E\\").trim(), name("\\E\\"));
        assert_eq!(name("E\\N\\  "), "_~EN~_  ");
    }

    /// A joined `PORT.ENTRY` reads back as its parts do, also where markup
    /// would run across the `.`.
    #[test]
    fn joined_parts_read_back_across_the_dot() {
        let joined = join(&["*A\\", "B\\*"]);
        let want: Vec<(char, bool)> = [('*', false), ('A', true), ('.', false)]
            .into_iter()
            .chain([('B', true), ('*', false)])
            .collect();
        assert_eq!(read(&joined), want, "{joined}");
        assert_eq!(join(&["B\\U\\S\\", "D\\0\\"]), "_~BUS~_._~D0~_");
        assert_eq!(join(&["P", "A*"]), "P.A*");
    }
}

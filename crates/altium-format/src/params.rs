//! `|KEY=VALUE|KEY=VALUE` property lists — the text payload of most records.

use std::collections::HashMap;

/// One record's properties, in file order.
///
/// Keys compare case-insensitively: the same property shows up as
/// `LOCATION.X` in one file version and `Location.X` in another.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Params {
    entries: Vec<(String, String)>,
    ansi_pipe_assumed: bool,
    /// The ANSI form of each value a `%UTF8%` form replaced.
    ansi_forms: Vec<(String, String)>,
}

/// Decode legacy ANSI text. Altium writes the system code page; Windows-1252
/// is the overwhelmingly common one and is a superset of ASCII.
pub fn decode_ansi(bytes: &[u8]) -> String {
    let (text, _, _) = encoding_rs::WINDOWS_1252.decode(bytes);
    text.into_owned()
}

/// The byte that stands for `|` inside a record value, where a raw `|`
/// would end the field (`docs/FORMAT_NOTES.md`).
const PIPE_ANSI: u8 = 0x8E;
/// The character the `%UTF8%` form of a value uses for the same `|`.
const PIPE_UTF8: char = '\u{A6}';

/// Decode one ANSI record value, `0x8E` standing for `|`.
fn decode_value(bytes: &[u8]) -> String {
    bytes
        .split(|&b| b == PIPE_ANSI)
        .map(decode_ansi)
        .collect::<Vec<_>>()
        .join("|")
}

/// The `%UTF8%` form `text` of a value whose ANSI form is `ansi`: the `¦`
/// that stand where the ANSI form has `0x8E` become `|`. The ANSI form's
/// `0x8E` and `0xA6` (a real `¦`) pair, in order, with the UTF-8 form's `¦`.
fn unescape_utf8(ansi: &[u8], text: &str) -> String {
    if !ansi.contains(&PIPE_ANSI) {
        return text.to_string();
    }
    let mut marks = ansi.iter().filter(|&&b| b == PIPE_ANSI || b == 0xA6);
    text.chars()
        .map(|c| match c {
            PIPE_UTF8 if marks.next() == Some(&PIPE_ANSI) => '|',
            c => c,
        })
        .collect()
}

impl Params {
    /// Parse a raw payload. Trailing NULs are ignored. A `%UTF8%KEY` entry
    /// carries the UTF-8 form of `KEY` and replaces the ANSI value. A `|`
    /// inside a value is byte `0x8E` in the ANSI form and `¦` at the same
    /// place in the UTF-8 form; see [`Params::ansi_pipe_assumed`].
    pub fn parse(raw: &[u8]) -> Self {
        struct Entry<'a> {
            key: String,
            value: String,
            ansi: Option<&'a [u8]>,
            utf8: bool,
        }
        let end = raw.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
        let raw = &raw[..end];
        let mut entries: Vec<Entry> = Vec::new();
        let mut utf8: Vec<(String, &[u8])> = Vec::new();
        for field in raw.split(|&b| b == b'|') {
            if field.is_empty() {
                continue;
            }
            let Some(eq) = field.iter().position(|&b| b == b'=') else {
                continue;
            };
            let (k, v) = (&field[..eq], &field[eq + 1..]);
            let key = decode_ansi(k);
            if let Some(stripped) = key.strip_prefix("%UTF8%") {
                utf8.push((stripped.to_string(), v));
            } else {
                entries.push(Entry {
                    key,
                    value: decode_value(v),
                    ansi: Some(v),
                    utf8: false,
                });
            }
        }
        // The first entry of each key, keys folded as `eq_ignore_ascii_case`
        // folds them: a `%UTF8%` form finds its entry in one lookup, not a
        // scan of the record (#179).
        let mut first: HashMap<String, usize> = HashMap::new();
        for (at, e) in entries.iter().enumerate() {
            first.entry(e.key.to_ascii_lowercase()).or_insert(at);
        }
        let mut ansi_forms = Vec::new();
        for (k, v) in utf8 {
            let text = String::from_utf8_lossy(v);
            let folded = k.to_ascii_lowercase();
            match first.get(&folded).map(|&at| &mut entries[at]) {
                Some(e) => {
                    if !e.utf8
                        && let Some(a) = e.ansi
                    {
                        ansi_forms.push((e.key.clone(), decode_value(a)));
                    }
                    e.value = match e.ansi {
                        Some(a) => unescape_utf8(a, &text),
                        None => text.into_owned(),
                    };
                    e.utf8 = true;
                }
                None => {
                    first.insert(folded, entries.len());
                    entries.push(Entry {
                        key: k,
                        value: text.into_owned(),
                        ansi: None,
                        utf8: true,
                    });
                }
            }
        }
        let ansi_pipe_assumed = entries
            .iter()
            .any(|e| !e.utf8 && e.ansi.is_some_and(|a| a.contains(&PIPE_ANSI)));
        Self {
            entries: entries.into_iter().map(|e| (e.key, e.value)).collect(),
            ansi_pipe_assumed,
            ansi_forms,
        }
    }

    /// The ANSI form of `key`'s value when a `%UTF8%` form replaced it
    /// (#92: a Storage row may be named by either).
    pub fn ansi_form(&self, key: &str) -> Option<&str> {
        (self.ansi_forms.iter())
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.as_str())
    }

    /// A value had byte `0x8E` and no `%UTF8%` form, and was read as `|`.
    /// In such a value a real `Ž` (Windows-1252 `0x8E`) cannot be told
    /// apart from an escaped `|`.
    pub fn ansi_pipe_assumed(&self) -> bool {
        self.ansi_pipe_assumed
    }

    pub fn from_pairs<K: Into<String>, V: Into<String>>(
        pairs: impl IntoIterator<Item = (K, V)>,
    ) -> Self {
        Self {
            entries: pairs
                .into_iter()
                .map(|(k, v)| (k.into(), v.into()))
                .collect(),
            ansi_pipe_assumed: false,
            ansi_forms: Vec::new(),
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.entries.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.as_str())
    }

    pub fn str(&self, key: &str) -> &str {
        self.get(key).unwrap_or("")
    }

    pub fn string(&self, key: &str) -> String {
        self.str(key).to_string()
    }

    pub fn i64(&self, key: &str) -> Option<i64> {
        self.get(key).and_then(value_i64)
    }

    pub fn i32_or(&self, key: &str, default: i32) -> i32 {
        self.i64(key)
            .and_then(|v| i32::try_from(v).ok())
            .unwrap_or(default)
    }

    pub fn f64(&self, key: &str) -> Option<f64> {
        self.get(key).and_then(value_f64)
    }

    pub fn f64_or(&self, key: &str, default: f64) -> f64 {
        self.f64(key).unwrap_or(default)
    }

    /// Altium booleans are `T` / `F`; older files also use `TRUE` / `1`.
    pub fn bool(&self, key: &str) -> bool {
        self.get(key).is_some_and(value_bool)
    }

    /// A length in a schematic file, in mils: the integer part counts
    /// 10-mil units and `KEY_FRAC` adds 1/100000 of a unit.
    pub fn sch_mils(&self, key: &str) -> f64 {
        let whole = self.i64(key).unwrap_or(0) as f64;
        let frac = self.i64(&format!("{key}_FRAC")).unwrap_or(0) as f64;
        (whole + frac / 100_000.0) * 10.0
    }

    /// A PCB text-record length such as `12.5mil` or `0.3mm`, in mils.
    /// A bare number is taken as mils.
    pub fn pcb_mils(&self, key: &str) -> Option<f64> {
        self.get(key).and_then(parse_length_mils)
    }

    /// The value of every `<name><n>` key by `n` ([`key_index`]), the
    /// first of a repeated key winning, as [`Params::get`] takes it. One
    /// pass over the record, where a `get` per `n` would scan it once each.
    pub(crate) fn indexed(&self, name: &str) -> HashMap<i64, &str> {
        let mut values = HashMap::new();
        for (key, value) in self.iter() {
            if let Some(n) = key_index(key, name) {
                values.entry(n).or_insert(value);
            }
        }
        values
    }
}

/// The number `key` gives after `name`: `name` (case ignored, as
/// [`Params::get`] ignores it) followed by the number written plainly, as
/// `format!("{name}{n}")` writes it, so `LibRef01` is not `LibRef1`.
pub(crate) fn key_index(key: &str, name: &str) -> Option<i64> {
    let head = key.get(..name.len())?;
    let rest = &key[name.len()..];
    let n = rest.parse::<i64>().ok()?;
    (head.eq_ignore_ascii_case(name) && n.to_string() == rest).then_some(n)
}

/// A value read as [`Params::i64`] reads it.
pub(crate) fn value_i64(v: &str) -> Option<i64> {
    v.trim().parse().ok()
}

/// A value read as [`Params::f64`] reads it: finite only.
pub(crate) fn value_f64(v: &str) -> Option<f64> {
    v.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

/// A value read as [`Params::bool`] reads it: `T`, `TRUE` or `1`.
pub(crate) fn value_bool(v: &str) -> bool {
    matches!(v.trim().to_ascii_uppercase().as_str(), "T" | "TRUE" | "1")
}

/// Parse `"12.5mil"`, `"0.3mm"`, `"35um"`, `"0.1in"` or a bare number
/// (mils).
pub fn parse_length_mils(raw: &str) -> Option<f64> {
    let s = raw.trim().to_ascii_lowercase();
    let (num, scale) = if let Some(n) = s.strip_suffix("mil") {
        (n, 1.0)
    } else if let Some(n) = s.strip_suffix("um") {
        (n, 1.0 / 25.4)
    } else if let Some(n) = s.strip_suffix("mm") {
        (n, 1.0 / 0.0254)
    } else if let Some(n) = s.strip_suffix("in") {
        (n, 1000.0)
    } else {
        (s.as_str(), 1.0)
    };
    num.trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .map(|v| v * scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pairs_and_ignores_trailing_nul() {
        let p = Params::parse(b"|RECORD=1|LibReference=RES|OwnerPartId=-1\0");
        assert_eq!(p.str("record"), "1");
        assert_eq!(p.str("LIBREFERENCE"), "RES");
        assert_eq!(p.i64("OwnerPartId"), Some(-1));
    }

    #[test]
    fn utf8_variant_wins_over_ansi() {
        let p = Params::parse("|Text=?|%UTF8%Text=Ω|".as_bytes());
        assert_eq!(p.str("Text"), "Ω");
    }

    #[test]
    fn escaped_pipe_in_a_value() {
        // As in `simple.SchDoc`'s pin records: `SwapIDPart` is `|&|`.
        let p = Params::parse(b"|%UTF8%SwapIDPart=\xc2\xa6&\xc2\xa6|SwapIDPart=\x8e&\x8e|");
        assert_eq!(p.str("SwapIDPart"), "|&|");
        let p = Params::parse(b"|Name=Netlist|Text=A\x8eB\x8eC|");
        assert_eq!(p.str("Text"), "A|B|C");
        assert_eq!(p.str("Name"), "Netlist");
    }

    #[test]
    fn repeated_and_new_utf8_keys_mix_with_escapes() {
        // UTF-8-only keys (one repeated) after and between escaped ANSI ones.
        let p = Params::parse(
            b"|A=x\x8ey|%UTF8%New=n1|%UTF8%New=n2|B=b|%UTF8%A=x\xc2\xa6y|%UTF8%Other=o|%UTF8%B=c\xc2\xa6d|",
        );
        assert_eq!(p.str("A"), "x|y");
        assert_eq!(p.str("New"), "n2");
        assert_eq!(p.str("Other"), "o");
        assert_eq!(p.str("B"), "c\u{A6}d");
    }

    /// A `%UTF8%` form replaces the first entry of its key, the key's case
    /// aside; a later entry of the same key keeps its value (#179).
    #[test]
    fn a_utf8_form_replaces_the_first_entry_of_its_key_in_any_case() {
        let p = Params::parse(b"|Name=a|NAME=b|%UTF8%name=c|%UTF8%Fresh=f|%UTF8%FRESH=g|");
        let got: Vec<_> = p.iter().collect();
        assert_eq!(got, [("Name", "c"), ("NAME", "b"), ("Fresh", "g")]);
        assert_eq!(p.ansi_form("NAME"), Some("a"));
    }

    /// A record of many `%UTF8%` keys is read in one pass: 200,000 forms,
    /// half replacing an ANSI entry and half new, keep their entries and
    /// order. Matched one by one against the record's entries, as before
    /// #179, this was some 10^10 key compares.
    #[test]
    fn a_record_of_many_utf8_keys_is_read_at_once() {
        const N: usize = 100_000;
        let mut raw = Vec::new();
        for i in 0..N {
            raw.extend_from_slice(format!("|K{i}=a{i}").as_bytes());
        }
        for i in 0..2 * N {
            raw.extend_from_slice(format!("|%UTF8%k{i}=u{i}").as_bytes());
        }
        raw.push(b'|');
        let started = std::time::Instant::now();
        let p = Params::parse(&raw);
        assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
        let got: Vec<_> = p.iter().collect();
        assert_eq!(got.len(), 2 * N);
        for (i, (k, v)) in got.iter().enumerate() {
            let want_key = if i < N {
                format!("K{i}")
            } else {
                format!("k{i}")
            };
            assert_eq!((*k, *v), (want_key.as_str(), format!("u{i}").as_str()));
        }
        assert_eq!(p.ansi_form("K7"), Some("a7"));
    }

    #[test]
    fn random_records_never_panic() {
        // A small deterministic generator over the bytes that matter here.
        let alphabet: &[&[u8]] = &[
            b"|",
            b"=",
            b"%UTF8%",
            b"A",
            b"b",
            b"\x8e",
            b"\xa6",
            b"\xc2\xa6",
            b"\0",
            b"\xff",
        ];
        let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
        for _ in 0..20_000 {
            let mut raw = Vec::new();
            for _ in 0..(state % 40) {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                raw.extend_from_slice(alphabet[(state % alphabet.len() as u64) as usize]);
            }
            let p = Params::parse(&raw);
            for (k, _) in p.iter() {
                assert!(p.get(k).is_some());
            }
        }
    }

    #[test]
    fn real_broken_bars_and_escaped_pipes_by_position() {
        let p = Params::parse(b"|%UTF8%Text=a\xc2\xa6b\xc2\xa6c\xc2\xa6d|Text=a\xa6b\x8ec\xa6d|");
        assert_eq!(p.str("Text"), "a\u{A6}b|c\u{A6}d");
        assert!(!p.ansi_pipe_assumed());
    }

    #[test]
    fn an_ansi_only_escape_is_read_as_a_pipe_and_flagged() {
        let p = Params::parse(b"|Name=Netlist|Text=a\x8eb|");
        assert_eq!(p.str("Text"), "a|b");
        assert!(p.ansi_pipe_assumed());
        let p = Params::parse(b"|Text=a\x8eb|%UTF8%Text=a\xc2\xa6b|");
        assert_eq!(p.str("Text"), "a|b");
        assert!(!p.ansi_pipe_assumed());
        assert!(!Params::parse(b"|Text=ab|").ansi_pipe_assumed());
    }

    #[test]
    fn broken_bar_without_an_escape_is_kept() {
        // A real `¦` is `0xA6` in the ANSI form; no `0x8E`, no rewrite.
        let p = Params::parse(b"|%UTF8%Text=a\xc2\xa6b|Text=a\xa6b|");
        assert_eq!(p.str("Text"), "a\u{A6}b");
        let p = Params::parse("|%UTF8%Text=a¦b|".as_bytes());
        assert_eq!(p.str("Text"), "a\u{A6}b");
    }

    #[test]
    fn value_may_contain_equals() {
        let p = Params::parse(b"|Text=a=b|");
        assert_eq!(p.str("Text"), "a=b");
    }

    #[test]
    fn schematic_coordinates_combine_frac() {
        let p = Params::parse(b"|Location.X=12|Location.X_Frac=50000|");
        assert!((p.sch_mils("Location.X") - 125.0).abs() < 1e-9);
    }

    #[test]
    fn length_units() {
        assert_eq!(parse_length_mils("10mil"), Some(10.0));
        assert!((parse_length_mils("0.254mm").unwrap() - 10.0).abs() < 1e-9);
        assert_eq!(parse_length_mils("x"), None);
        // #86: micrometres, as stack rows may give them.
        assert!((parse_length_mils("35um").unwrap() - 35.0 / 25.4).abs() < 1e-9);
    }

    #[test]
    fn booleans() {
        let p = Params::parse(b"|A=T|B=F|C=TRUE|");
        assert!(p.bool("A") && !p.bool("B") && p.bool("C") && !p.bool("D"));
    }
}

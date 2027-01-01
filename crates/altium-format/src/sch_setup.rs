//! A schematic's page setup and font table, from the `RECORD=31` sheet
//! record (#106 split it out of `sch`). Layout: `docs/FORMAT_NOTES.md`,
//! "Schematic".

use std::collections::{HashMap, HashSet};

use crate::params::{Params, value_bool, value_f64, value_i64};
use crate::sch::Pt;

/// Page setup from the `RECORD=31` sheet record.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SheetSetup {
    pub style: i64,
    pub custom: Option<Pt>,
    /// The font table, by `FontID` (#106).
    pub fonts: HashMap<i64, Font>,
    /// `SystemFont`: the `FontID` of the sheet's default font.
    pub system_font: Option<i64>,
    /// The sheet shows metric units (`Display_Unit` odd); missing is imperial.
    pub metric: bool,
    /// The paper colour (`AreaColor`, BGR); `None` when not stored.
    pub paper: Option<u32>,
}

impl SheetSetup {
    /// Drawing size in mils.
    pub fn size(&self) -> Pt {
        if let Some(c) = self.custom {
            return c;
        }
        let (w, h) = match self.style {
            1 => (1550.0, 1110.0),
            2 => (2230.0, 1570.0),
            3 => (3150.0, 2230.0),
            4 => (4460.0, 3150.0),
            5 => (950.0, 750.0),
            6 => (1500.0, 950.0),
            7 => (2000.0, 1500.0),
            8 => (3200.0, 2000.0),
            9 => (4200.0, 3200.0),
            10 => (1100.0, 850.0),
            11 => (1400.0, 850.0),
            12 => (1700.0, 1100.0),
            _ => (1150.0, 760.0),
        };
        Pt::new(w * 10.0, h * 10.0)
    }

    /// Font size in points for a `FontID`.
    pub fn font_size(&self, id: i64) -> f64 {
        self.fonts.get(&id).map_or(10.0, |f| f.size)
    }

    /// The font of a `FontID`, when the table holds it.
    pub fn font(&self, id: i64) -> Option<&Font> {
        self.fonts.get(&id)
    }

    /// Whether `SystemFont` names a font of the table. When it does not
    /// (missing, or no such font), font 1 is taken as the default, as a
    /// record without `FontID` takes font 1.
    pub fn names_default_font(&self) -> bool {
        self.system_font
            .is_some_and(|id| self.fonts.contains_key(&id))
    }

    /// The default font: `SystemFont`'s, else font 1.
    pub fn default_font(&self) -> Option<&Font> {
        let named = self.system_font.and_then(|id| self.font(id));
        named.or_else(|| self.font(1))
    }

    /// The family of a `FontID` when it is not the default font's family;
    /// `None` for the default family, an unnamed font, or a table with no
    /// default font at all.
    pub fn font_family(&self, id: i64) -> Option<&str> {
        let default = self.default_font()?;
        let family = self.font(id)?.family.trim();
        (!family.is_empty() && !family.eq_ignore_ascii_case(default.family.trim()))
            .then_some(family)
    }
}

/// One font of the sheet's font table (`RECORD=31`, `<key><n>` for font `n`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Font {
    /// `Size<n>`, in points.
    pub size: f64,
    /// `FontName<n>`.
    pub family: String,
    /// `Bold<n>`.
    pub bold: bool,
    /// `Italic<n>`.
    pub italic: bool,
    /// `Underline<n>`.
    pub underline: bool,
    /// `Rotation<n>`, in degrees.
    pub rotation: i64,
}

/// The keys of one font of the table: `<name><n>` for font `n`.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum FontKey {
    Size,
    FontName,
    Bold,
    Italic,
    Underline,
    Rotation,
}

const FONT_KEYS: [(&str, FontKey); 6] = [
    ("Size", FontKey::Size),
    ("FontName", FontKey::FontName),
    ("Bold", FontKey::Bold),
    ("Italic", FontKey::Italic),
    ("Underline", FontKey::Underline),
    ("Rotation", FontKey::Rotation),
];

/// The font key `key` is and the font it names: a name of [`FONT_KEYS`]
/// (case ignored, as [`Params::get`] ignores it) followed by the font's
/// number written plainly, as `format!("Size{n}")` writes it.
fn font_key(key: &str) -> Option<(FontKey, i64)> {
    FONT_KEYS.iter().find_map(|&(name, field)| {
        let head = key.get(..name.len())?;
        let rest = &key[name.len()..];
        let id = rest.parse::<i64>().ok()?;
        (head.eq_ignore_ascii_case(name) && id.to_string() == rest).then_some((field, id))
    })
}

/// The font table: fonts 1 to `FontIdCount`, each key taken where it first
/// appears, as [`Params::get`] takes it. One pass over the record's keys,
/// so a crafted count or a record of many keys costs no more than reading
/// it (#174); a count past the record's keys is cut there, since each font
/// of a real table has keys of its own.
fn font_table(p: &Params) -> HashMap<i64, Font> {
    let keys = i64::try_from(p.iter().count()).unwrap_or(i64::MAX);
    let n = p.i64("FontIdCount").unwrap_or(0).min(keys);
    let blank = || Font {
        size: 10.0,
        ..Font::default()
    };
    let mut fonts: HashMap<i64, Font> = HashMap::new();
    let mut taken = HashSet::new();
    for (key, value) in p.iter() {
        let Some((field, id)) = font_key(key) else {
            continue;
        };
        if !(1..=n).contains(&id) || !taken.insert((field, id)) {
            continue;
        }
        let font = fonts.entry(id).or_insert_with(blank);
        match field {
            FontKey::Size => font.size = value_f64(value).unwrap_or(10.0),
            FontKey::FontName => font.family = value.to_string(),
            FontKey::Bold => font.bold = value_bool(value),
            FontKey::Italic => font.italic = value_bool(value),
            FontKey::Underline => font.underline = value_bool(value),
            FontKey::Rotation => font.rotation = value_i64(value).unwrap_or(0),
        }
    }
    // A font the count names with no key of its own reads as before: 10 pt,
    // no family. At most one per key of the record.
    for id in 1..=n {
        fonts.entry(id).or_insert_with(blank);
    }
    fonts
}

pub(crate) fn sheet_setup(p: &Params) -> SheetSetup {
    let fonts = font_table(p);
    let custom = p.bool("UseCustomSheet").then(|| {
        Pt::new(
            p.i64("CustomX").unwrap_or(1150) as f64 * 10.0,
            p.i64("CustomY").unwrap_or(760) as f64 * 10.0,
        )
    });
    SheetSetup {
        style: p.i64("SheetStyle").unwrap_or(0),
        custom,
        fonts,
        system_font: p.i64("SystemFont"),
        metric: p.i64("Display_Unit").is_some_and(|u| u % 2 != 0),
        paper: p.i64("AreaColor").and_then(|c| u32::try_from(c).ok()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A crafted `FontIdCount` is cut at the record's keys: the table is
    /// read at once, its fonts as they are.
    #[test]
    fn a_font_count_past_the_records_keys_is_cut() {
        let header = format!(
            "|RECORD=31|FontIdCount={}|Size1=9|FontName1=Arial|",
            i64::MAX
        );
        let setup = sheet_setup(&Params::parse(header.as_bytes()));
        assert_eq!(setup.fonts.len(), 4, "cut at the record's 4 keys");
        assert_eq!(setup.font(1).unwrap().family, "Arial");
        assert_eq!(setup.font_size(1), 9.0);
        assert_eq!(
            setup.font(4),
            Some(&Font {
                size: 10.0,
                ..Font::default()
            })
        );
    }

    /// A record of many keys and a crafted count is read in one pass: each
    /// key looked at once, not once per font (#174).
    #[test]
    fn a_record_of_many_keys_is_read_in_one_pass() {
        let mut header = format!("|RECORD=31|FontIdCount={}|", i64::MAX);
        for i in 0..200_000 {
            header.push_str(&format!("Junk{i}=x|"));
        }
        header.push_str("Size7=12|FontName7=Arial|Bold7=T|size7=99|Rotation7=90|");
        let started = std::time::Instant::now();
        let setup = sheet_setup(&Params::parse(header.as_bytes()));
        assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
        let seven = setup.font(7).unwrap();
        assert_eq!(
            seven.size, 12.0,
            "the first key of a name wins, case ignored"
        );
        assert_eq!(seven.family, "Arial");
        assert!(seven.bold && !seven.italic);
        assert_eq!(seven.rotation, 90);
        assert_eq!(setup.fonts.len(), 200_007);
    }

    /// A font key is its name and the font's number written plainly.
    #[test]
    fn a_font_key_names_its_field_and_font() {
        assert!(matches!(font_key("Size12"), Some((FontKey::Size, 12))));
        assert!(matches!(
            font_key("fontname3"),
            Some((FontKey::FontName, 3))
        ));
        assert!(font_key("Size01").is_none(), "not as Size1 is written");
        assert!(font_key("Size+1").is_none());
        assert!(font_key("Size").is_none());
        assert!(font_key("FontIdCount").is_none());
    }

    /// #106: the font table reads each font's size, family and style, and a
    /// family other than the default font's is the only one a text carries.
    #[test]
    fn the_font_table_reads_family_and_style_and_names_the_default() {
        let header = "|RECORD=31|FontIdCount=3|Size1=10|FontName1=Times New Roman|\
            Size2=8|FontName2=Calibri|Size3=6|FontName3=calibri|Bold3=T|Italic3=T|\
            Underline3=T|Rotation3=90|SystemFont=2|";
        let setup = sheet_setup(&Params::parse(header.as_bytes()));
        assert_eq!(setup.system_font, Some(2));
        assert_eq!(setup.font_size(2), 8.0);
        let third = setup.font(3).unwrap();
        assert!(third.bold && third.italic && third.underline);
        assert_eq!(third.rotation, 90);
        assert_eq!(setup.font_family(1), Some("Times New Roman"));
        assert_eq!(setup.font_family(2), None, "the default font");
        assert_eq!(setup.font_family(3), None, "the default family, any case");
        assert_eq!(setup.font_family(9), None, "no such font");

        // No SystemFont, or one the table lacks: font 1 is the default.
        for header in [
            "|FontIdCount=2|FontName1=Arial|FontName2=Calibri|",
            "|FontIdCount=2|FontName1=Arial|FontName2=Calibri|SystemFont=9|",
        ] {
            let fallback = sheet_setup(&Params::parse(header.as_bytes()));
            assert!(!fallback.names_default_font(), "{header}");
            assert_eq!(fallback.font_family(1), None, "{header}");
            assert_eq!(fallback.font_family(2), Some("Calibri"), "{header}");
        }
        assert!(setup.names_default_font());
    }
}
